//! The load counts on their own (#2451); what programs see of them is in
//! `image2451_tests.rs` and `datafile2451_tests.rs`.

use super::*;

const TOP: u32 = 0x1000_0000;
const LOW: u32 = 0x1100_0000;

/// A process with a file for each of the DLLs `names` on its drive.
fn process(tag: &str, names: &[&str]) -> (ApiContext, Vec<PathBuf>) {
    let root = crate::win32::crt::TestDir::drive(tag).kept();
    let files: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
    for file in &files {
        std::fs::write(file, b"MZ").unwrap();
    }
    (ApiContext::default(), files)
}

fn held(file: &std::path::Path) -> bool {
    shares::with(|s| s.loaded_as(&file.to_string_lossy())).is_some()
}

#[test]
fn a_file_is_held_from_the_mapping_to_the_last_release() {
    let (ctx, files) = process("modrefs-count", &["top.dll"]);
    mapped(&ctx, TOP, Some(files[0].clone()));
    assert!(held(&files[0]), "while it starts");
    ready(&ctx, TOP);
    add(&ctx, TOP);
    add(&ctx, TOP);
    assert_eq!(count(&ctx, TOP), Some(2));
    release(&ctx, TOP);
    assert!(held(&files[0]));
    release(&ctx, TOP);
    assert!(!held(&files[0]));
    // Freed once too often: nothing. Loaded again: held again.
    release(&ctx, TOP);
    assert_eq!(count(&ctx, TOP), Some(0));
    add(&ctx, TOP);
    assert!(held(&files[0]));
}

#[test]
fn a_dll_that_does_not_start_lets_go_of_its_file_and_of_what_it_needed() {
    let (ctx, files) = process("modrefs-failed", &["top.dll", "low.dll"]);
    mapped(&ctx, TOP, Some(files[0].clone()));
    mapped(&ctx, LOW, Some(files[1].clone()));
    ready(&ctx, LOW);
    needs(&ctx, TOP, LOW);
    failed(&ctx, TOP);
    assert!(!held(&files[0]) && !held(&files[1]));
}

#[test]
fn two_dlls_that_import_each_other_go_together() {
    let (ctx, files) = process("modrefs-cycle", &["top.dll", "low.dll"]);
    // TOP is loaded; its import LOW imports TOP, which is being loaded.
    mapped(&ctx, TOP, Some(files[0].clone()));
    mapped(&ctx, LOW, Some(files[1].clone()));
    needs(&ctx, LOW, TOP);
    ready(&ctx, LOW);
    needs(&ctx, TOP, LOW);
    needs(&ctx, TOP, LOW);
    ready(&ctx, TOP);
    add(&ctx, TOP);
    assert_eq!(count(&ctx, LOW), Some(1), "held once, however many of its functions are imported");
    release(&ctx, TOP);
    assert!(!held(&files[0]) && !held(&files[1]));
}

#[test]
fn get_module_handle_ex_counts_pins_or_leaves_the_count() {
    let (ctx, files) = process("modrefs-given", &["top.dll"]);
    mapped(&ctx, TOP, Some(files[0].clone()));
    ready(&ctx, TOP);
    add(&ctx, TOP);
    handle_given(&ctx, TOP, UNCHANGED_REFCOUNT);
    assert_eq!(count(&ctx, TOP), Some(1));
    handle_given(&ctx, TOP, 0);
    assert_eq!(count(&ctx, TOP), Some(2));
    handle_given(&ctx, TOP, PIN);
    for _ in 0..3 {
        release(&ctx, TOP);
    }
    assert!(held(&files[0]), "pinned until the process ends");
}

#[test]
fn a_dll_the_process_started_with_is_not_counted() {
    let (ctx, _) = process("modrefs-start", &[]);
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "start.dll".into(), image_base: TOP, size: 0x1000, ..Default::default() });
    add(&ctx, TOP);
    assert_eq!(count(&ctx, TOP), None);
    release(&ctx, TOP);
    // One OTW provides itself is, from its first LoadLibrary.
    add(&ctx, LOW);
    assert_eq!(count(&ctx, LOW), Some(1));
}
