//! The x86_64 kernel's build (#289): its own target, UEFI with SSE.
//! Rust's `x86_64-unknown-uefi` is soft-float: every f32 operation in the
//! kernel (Direct3D's shader interpreter, OpenGL, GDI's blending) was a
//! call into compiler-builtins, and Firefox's GPU process drew a 512x512
//! WebRender tile in up to a second on a 4-CPU VM. These tests read the
//! files the build uses; they build nothing.

#[allow(unused_imports)]
use crate::prelude::*;

const TARGET: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../baremetal/x86_64-otw-uefi.json"));
const CONFIG: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../baremetal/.cargo/config.toml"));
const IMAGE_SCRIPT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/build-os-image.sh"));
const HEAP: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../baremetal/src/heap.rs"));
const ARCH: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../baremetal/src/arch/x86_64/mod.rs"));

/// A string field of the target spec, as written (`"name": "value"`).
fn field<'a>(name: &str) -> Option<&'a str> {
    let key = format!("\"{name}\":");
    let at = TARGET.find(&key)? + key.len();
    let rest = TARGET[at..].trim_start().strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

#[test]
fn the_kernel_target_has_sse_and_the_hardware_float_abi() {
    let features = field("features").expect("features");
    let features: Vec<&str> = features.split(',').collect();
    assert!(features.contains(&"+sse") && features.contains(&"+sse2"), "{features:?}");
    assert!(!features.iter().any(|f| f.contains("soft-float") || *f == "-sse" || *f == "-sse2"), "{features:?}");
    assert_eq!(field("rustc-abi"), None, "the soft-float ABI");
    // Otherwise the same UEFI application as x86_64-unknown-uefi.
    assert_eq!(field("arch"), Some("x86_64"));
    assert_eq!(field("os"), Some("uefi"));
    assert_eq!(field("entry-name"), Some("efi_main"));
    assert_eq!(field("llvm-target"), Some("x86_64-unknown-windows"));
    assert!(TARGET.contains("/subsystem:efi_application"));
}

#[test]
fn the_kernel_target_gets_the_same_crypto_settings_as_the_uefi_target() {
    // The RustCrypto cfgs (portable code, no AES-NI) apply to both.
    let section = |name: &str| -> Vec<String> {
        let start = CONFIG.find(&format!("[target.{name}]")).unwrap_or_else(|| panic!("[target.{name}]"));
        let body = &CONFIG[start..];
        let end = body.find(']').and_then(|first| body[first + 1..].find("\n[").map(|e| first + 1 + e)).unwrap_or(body.len());
        body[..end].lines().map(str::trim).filter(|l| l.starts_with('"')).map(String::from).collect()
    };
    let ours = section("x86_64-otw-uefi");
    assert!(!ours.is_empty());
    assert_eq!(ours, section("x86_64-unknown-uefi"));
}

#[test]
fn the_image_builds_the_x86_64_kernel_for_its_own_target() {
    assert!(IMAGE_SCRIPT.contains("KERNEL_TARGET=\"$ROOT/baremetal/x86_64-otw-uefi.json\""));
    assert!(IMAGE_SCRIPT.contains("-Z build-std=core,alloc,compiler_builtins"));
    // Packed into the boot stub for the ESP (#1782).
    assert!(IMAGE_SCRIPT.contains("KERNEL_EFI=\"$ROOT/baremetal/target/$kernel_dir/release/otw-kernel.efi\""));
    assert!(IMAGE_SCRIPT.contains("pack-kernel.py\" \"$KERNEL_EFI\" \"$KERNEL_EFI.section\""));
    assert!(IMAGE_SCRIPT.contains("pack-kernel \"$STUB_EFI\" \"$KERNEL_EFI\" \"$KERNEL_EFI.section\" \"$PACKED_EFI\""));
}

#[test]
fn an_interrupt_gives_the_kernel_its_own_mxcsr_after_saving_the_programs() {
    // The program's MXCSR (unmasked exceptions, flush to zero) must not
    // apply to the kernel's floating point; it is saved with the vector
    // state and comes back with it.
    let stub = &ARCH[ARCH.find("\"otw_interrupt_common:\"").expect("the stub")..];
    let save = stub.find("\"fxsave64 [rsp]\"").expect("fxsave");
    let load = stub.find("\"ldmxcsr [rip + {mxcsr}]\"").expect("ldmxcsr");
    let call = stub.find("\"call {handler}\"").expect("call");
    assert!(save < load && load < call);
    assert!(ARCH.contains("pub static OTW_KERNEL_MXCSR: u32 = 0x1F80;"));
}

#[test]
fn a_fresh_kernel_task_calls_its_entry_with_an_aligned_stack() {
    // SSE code keeps 16-byte values on the stack (movaps): a task whose
    // first function started with RSP 16-byte aligned (not 8 past) took a
    // general protection fault on the first VM boot with SSE on. The
    // frame has nine slots under the aligned top: otw_switch pops six,
    // `ret` takes the seventh, and the entry's `call` then pushes onto
    // `top - 16`, so the callee starts at `top - 24`, 8 past a multiple
    // of 16.
    const SWITCH: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../baremetal/src/arch/x86_64/switch.rs"));
    assert!(SWITCH.contains("top - 9 * 8"), "the frame's size");
    assert!(SWITCH.contains("\"push rbx\", \"push rbp\", \"push r12\", \"push r13\", \"push r14\", \"push r15\""), "six registers");
    let top: u64 = 0x1000;
    let frame = top - 9 * 8;
    let at_call = frame + 6 * 8 + 8;
    assert_eq!(at_call % 16, 0);
    assert_eq!((at_call - 8) % 16, 8);
}

#[test]
fn the_kernels_build_on_the_stable_toolchain() {
    // No unstable flag for any target and no RUSTC_BOOTSTRAP for every
    // build (#422): `cargo build --target aarch64-unknown-uefi` and
    // `--target x86_64-unknown-uefi` are stable builds. The image's x86_64
    // kernel (-Zbuild-std) sets RUSTC_BOOTSTRAP=1 on its own command line.
    let settings: Vec<&str> = CONFIG.lines().map(str::trim).filter(|l| !l.starts_with('#')).collect();
    assert!(!settings.iter().any(|l| l.contains("-Z")), "{settings:?}");
    assert!(!settings.iter().any(|l| l.contains("RUSTC_BOOTSTRAP")), "{settings:?}");
    // (The ARM64 kernel may have flags of its own, stable ones: its
    // frame pointers and linker map for the crash screen, #28.)
    // (And the boot stub, when the toolchain has no UEFI target, #1782.)
    assert_eq!(IMAGE_SCRIPT.matches("RUSTC_BOOTSTRAP=1 cargo build").count(), 3);
}

#[test]
fn the_heaps_entry_points_are_never_inlined() {
    // With fat LTO, LLVM inlined the heap (its lock, counters and the
    // lock-count of the running task) at every allocation and free of
    // the ARM64 kernel, where reading the CPU's index is one instruction:
    // 18.4 MB of kernel against 12.0 MB with these two calls (#422).
    let body = &HEAP[HEAP.find("unsafe impl GlobalAlloc for Heap").expect("the GlobalAlloc impl")..];
    for name in ["alloc", "dealloc"] {
        let at = body.find(&format!("unsafe fn {name}(")).unwrap_or_else(|| panic!("fn {name}"));
        let before = body[..at].trim_end();
        assert!(before.ends_with("#[inline(never)]"), "{name} is not #[inline(never)]");
    }
}

#[test]
fn the_kernel_defines_the_128_bit_float_conversions_for_its_own_target() {
    // compiler_builtins' UEFI forms of these take the number in RCX and RDX;
    // this target's code passes its address in RCX (#1698): the kernel's
    // own definitions, only where SSE is on, take their place.
    const SHIM: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../baremetal/src/arch/x86_64/int_float.rs"));
    for (name, from, to) in [("__floattidf", "i128", "f64"), ("__floatuntidf", "u128", "f64"), ("__floattisf", "i128", "f32"), ("__floatuntisf", "u128", "f32")] {
        let at = SHIM.find(&format!("pub extern \"C\" fn {name}(")).unwrap_or_else(|| panic!("{name}"));
        assert!(SHIM[..at].trim_end().ends_with("#[no_mangle]"), "{name} keeps its name");
        let signature = &SHIM[at..at + SHIM[at..].find('{').unwrap()];
        assert!(signature.contains(&format!(": {from})")) && signature.contains(&format!("-> {to}")), "{signature}");
    }
    assert!(ARCH.contains("#[cfg(target_feature = \"sse2\")]\npub mod int_float;"), "only for the SSE target");
    assert!(field("os") == Some("uefi") && field("features").is_some_and(|f| f.split(',').any(|f| f == "+sse2")), "the target the shims are for");
}
