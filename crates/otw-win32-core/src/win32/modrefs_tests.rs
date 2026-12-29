//! What holds a DLL, on its own (#2451, #2599); what programs see of it is
//! in `image2451_tests.rs`, `datafile2451_tests.rs` and
//! `unload2599_tests.rs`.

use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::LoadedModule;

const TOP: u32 = 0x1000_0000;
const LOW: u32 = 0x1100_0000;
const SIZE: u32 = 0x1000;

/// A process with a file for each of the DLLs `names` on its drive.
fn process(tag: &str, names: &[&str]) -> (ApiContext, Sparse, Vec<PathBuf>) {
    let root = crate::win32::crt::TestDir::drive(tag).kept();
    let files: Vec<PathBuf> = names.iter().map(|name| root.join(name)).collect();
    for file in &files {
        std::fs::write(file, b"MZ").unwrap();
    }
    (ApiContext::default(), Sparse::new(4), files)
}

/// The loader maps a DLL of `file` at `base`.
fn map(ctx: &ApiContext, base: u32, file: &std::path::Path) {
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    ctx.modules.borrow_mut().push(LoadedModule { name, image_base: base, size: SIZE, ..Default::default() });
    mapped(ctx, base, Some(file.to_path_buf()));
}

fn held(file: &std::path::Path) -> bool {
    shares::with(|s| s.loaded_as(&file.to_string_lossy())).is_some()
}

fn listed(ctx: &ApiContext, base: u32) -> bool {
    ctx.modules.borrow().iter().any(|m| m.image_base == base)
}

#[test]
fn a_file_is_held_from_the_mapping_to_the_last_release() {
    let (ctx, mut m, files) = process("modrefs-count", &["top.dll"]);
    map(&ctx, TOP, &files[0]);
    assert!(held(&files[0]), "while it starts");
    ready(&ctx, TOP);
    add(&ctx, TOP);
    add(&ctx, TOP);
    assert_eq!(count(&ctx, TOP), Some(2));
    assert!(release(&ctx, &mut m, TOP));
    assert!(held(&files[0]) && listed(&ctx, TOP));
    assert!(release(&ctx, &mut m, TOP));
    assert!(!held(&files[0]) && !listed(&ctx, TOP));
    // Freed once too often: no module's.
    assert!(!release(&ctx, &mut m, TOP));
    assert_eq!(count(&ctx, TOP), None);
}

#[test]
fn a_64_bit_value_above_4_gib_frees_no_dll_at_its_low_half() {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let (ctx, _, files) = process("modrefs-high", &["top.dll"]);
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Sparse::new(8);
    map(&ctx, TOP, &files[0]);
    ready(&ctx, TOP);
    add(&ctx, TOP);
    let mut free = |handle: u64| {
        let args = Args::new(vec![handle], true);
        SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("FreeLibrary".into()), &args, 0).unwrap().value
    };
    assert_eq!(free(0x8_0000_0000 + u64::from(TOP)), 0);
    assert_eq!(ctx.shared.borrow().last_error, 126); // ERROR_MOD_NOT_FOUND
    assert_eq!(count(&ctx, TOP), Some(1), "it stays (#2028)");
    assert_eq!(free(TOP.into()), 1);
    assert!(!listed(&ctx, TOP));
}

/// FreeLibraryAndExitThread the same (#2246): a value above 4 GiB frees
/// nothing, the DLL's own handle does.
#[test]
fn a_thread_that_exits_with_a_value_above_4_gib_frees_no_dll() {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let (ctx, _, files) = process("modrefs-exit-high", &["top.dll"]);
    ctx.shared.borrow_mut().x64 = true;
    let mut m = Sparse::new(8);
    map(&ctx, TOP, &files[0]);
    ready(&ctx, TOP);
    add(&ctx, TOP);
    let mut exit = |handle: u64| {
        let args = Args::new(vec![handle, 0], true);
        SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("FreeLibraryAndExitThread".into()), &args, 0);
    };
    exit(0x8_0000_0000 + u64::from(TOP));
    assert_eq!(count(&ctx, TOP), Some(1), "it stays");
    // (That was the one thread here, and the process ended with it: the
    // next call is another thread's of a process that goes on, where a
    // FreeLibrary still unloads, #2879.)
    ctx.shared.borrow_mut().dll_notices = Default::default();
    exit(TOP.into());
    assert!(!listed(&ctx, TOP));
}

#[test]
fn a_dll_that_does_not_start_goes_with_what_it_needed() {
    let (ctx, mut m, files) = process("modrefs-failed", &["top.dll", "low.dll"]);
    map(&ctx, TOP, &files[0]);
    map(&ctx, LOW, &files[1]);
    ready(&ctx, LOW);
    needs(&ctx, TOP, LOW);
    crate::win32::unload::refused(&ctx, &mut m, TOP);
    assert!(!held(&files[0]) && !held(&files[1]));
    assert!(!listed(&ctx, TOP) && !listed(&ctx, LOW));
}

/// TOP is loaded; its import LOW imports TOP, which is being loaded.
fn cycle(ctx: &ApiContext, files: &[PathBuf]) {
    map(ctx, TOP, &files[0]);
    map(ctx, LOW, &files[1]);
    needs(ctx, LOW, TOP);
    ready(ctx, LOW);
    needs(ctx, TOP, LOW);
    needs(ctx, TOP, LOW);
    ready(ctx, TOP);
    add(ctx, TOP);
}

#[test]
fn two_dlls_that_import_each_other_go_together() {
    let (ctx, mut m, files) = process("modrefs-cycle", &["top.dll", "low.dll"]);
    cycle(&ctx, &files);
    assert_eq!(count(&ctx, LOW), Some(1), "held once, however many of its functions are imported");
    release(&ctx, &mut m, TOP);
    assert!(!held(&files[0]) && !held(&files[1]));
}

#[test]
fn two_dlls_that_import_each_other_stay_while_either_is_held() {
    let (ctx, mut m, files) = process("modrefs-cycle-held", &["top.dll", "low.dll"]);
    cycle(&ctx, &files);
    add(&ctx, LOW);
    release(&ctx, &mut m, TOP);
    assert!(listed(&ctx, TOP) && listed(&ctx, LOW), "LOW's imports of TOP are still called");
    release(&ctx, &mut m, LOW);
    assert!(!listed(&ctx, TOP) && !listed(&ctx, LOW));
}

#[test]
fn get_module_handle_ex_counts_pins_or_leaves_the_count() {
    let (ctx, mut m, files) = process("modrefs-given", &["top.dll"]);
    map(&ctx, TOP, &files[0]);
    ready(&ctx, TOP);
    add(&ctx, TOP);
    handle_given(&ctx, TOP, UNCHANGED_REFCOUNT);
    assert_eq!(count(&ctx, TOP), Some(1));
    handle_given(&ctx, TOP, 0);
    assert_eq!(count(&ctx, TOP), Some(2));
    handle_given(&ctx, TOP, PIN);
    for _ in 0..3 {
        assert!(release(&ctx, &mut m, TOP));
    }
    assert!(held(&files[0]) && listed(&ctx, TOP), "pinned until the process ends");
}

#[test]
fn a_dll_the_process_started_with_is_not_counted_and_never_goes() {
    let (ctx, mut m, files) = process("modrefs-start", &["low.dll"]);
    ctx.modules.borrow_mut().push(LoadedModule { name: "start.dll".into(), image_base: TOP, size: SIZE, ..Default::default() });
    add(&ctx, TOP);
    assert_eq!(count(&ctx, TOP), None);
    assert!(release(&ctx, &mut m, TOP) && release(&ctx, &mut m, TOP));
    assert!(listed(&ctx, TOP));
    // Nor does what it forwards to, however often that is freed.
    map(&ctx, LOW, &files[0]);
    ready(&ctx, LOW);
    needs(&ctx, TOP, LOW);
    add(&ctx, LOW);
    assert!(release(&ctx, &mut m, LOW) && release(&ctx, &mut m, LOW));
    assert!(listed(&ctx, LOW) && held(&files[0]));
}

#[test]
fn a_dll_otw_provides_is_counted_and_stays() {
    let (ctx, mut m, _) = process("modrefs-own", &[]);
    let version = crate::win32::kernel32::process_module_handle(&ctx, "version.dll").unwrap();
    add(&ctx, version);
    assert_eq!(count(&ctx, version), Some(1));
    assert!(release(&ctx, &mut m, version));
    assert_eq!(count(&ctx, version), Some(0));
    assert!(release(&ctx, &mut m, version), "a module's handle all the same");
}
