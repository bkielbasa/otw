//! The guest address space as the rest of the system sees it.
//!
//! [`GuestMemory`] is how code outside the CPU reads and writes a process's
//! memory and asks the CPU for services: calling guest code, unwinding to an
//! exception handler, yielding to other processes. System calls receive one
//! and return an [`ApiOutcome`].

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// Base of the guest heap used by LocalAlloc/GlobalAlloc/malloc.
pub const HEAP_BASE: u32 = 0x0080_0000;
/// Size of the guest heap (120 MiB, ending at 0x0800_0000).
pub const HEAP_SIZE: u32 = 0x0780_0000;
/// NTDLL's module handle in a 64-bit process: a page of PE headers
/// (without exports; GetProcAddress serves the functions) at the top of
/// the address space, clear of large reservations.
pub const NTDLL_HANDLE: u32 = 0xFFF0_0000;
/// The size of NTDLL's image.
pub const NTDLL_SIZE: u32 = 0x1_0000;
/// KERNEL32's module handle in a 64-bit process: an image of headers and
/// an export table (of stubs jumping to its functions), right above
/// NTDLL's. (The Win95 handle, 0xBFF70000, is in a 64-bit process's
/// memory pool: programs read a module's headers at its handle.)
pub const KERNEL32_HANDLE64: u32 = NTDLL_HANDLE + NTDLL_SIZE;
/// The size of KERNEL32's image in a 64-bit process.
pub const KERNEL32_SIZE64: u32 = 0x1_0000;
/// KERNELBASE's module handle in a 64-bit process (a page of headers
/// right above KERNEL32's image): the API sets (`api-ms-win-core-*`) are
/// it, not KERNEL32, and it exports functions KERNEL32 does not.
pub const KERNELBASE_HANDLE64: u32 = KERNEL32_HANDLE64 + KERNEL32_SIZE64;
/// The size of KERNELBASE's image in a 64-bit process.
pub const KERNELBASE_SIZE64: u32 = 0x1_0000;
/// win32u's module handle in a 64-bit process, above KERNELBASE's: the
/// system call stubs of USER32's message waits (`win32::nt::win32u`),
/// where Windows has a thread waiting for messages (#1602).
pub const WIN32U_HANDLE64: u32 = KERNELBASE_HANDLE64 + KERNELBASE_SIZE64;
/// The size of win32u's image, and of USER32's, in a 64-bit process.
pub const USER_IMAGE_SIZE64: u32 = 0x1_0000;
/// USER32's module handle in a 64-bit process, above win32u's: headers
/// and the place its GetMessage calls win32u's stub from
/// ([`USER32_RETURN`]).
pub const USER32_HANDLE64: u32 = WIN32U_HANDLE64 + USER_IMAGE_SIZE64;
/// win32u's handle in a 32-bit process (in the system DLLs' span; moved
/// down with it for a large-address-aware one, `system_handle32`).
pub const WIN32U_HANDLE32: u32 = 0xBE20_0000;
/// USER32's handle in a 32-bit process (Windows 95's address).
pub const USER32_HANDLE32: u32 = 0xBFF6_0000;
/// Where USER32's image has the return address of its call of win32u's
/// NtUserGetMessage (x86: and NtUserMsgWaitForMultipleObjectsEx), which a
/// thread waiting for messages has at its stack pointer, as on Windows
/// (`ctx1108.c` round 1602): a `ret` with no function table entry, a leaf
/// whose return address, at the stack pointer past it, is the program's
/// call.
pub const USER32_RETURN: u32 = 0x7FE0;
/// USER32's code there: `ret`.
pub const USER32_RETURN_CODE: [u8; 1] = [0xC3];

/// USER32's image of headers with its code at [`USER32_RETURN`].
fn user32_image(mut headers: Vec<u8>) -> Vec<u8> {
    headers.resize(USER32_RETURN as usize, 0);
    headers.extend_from_slice(&USER32_RETURN_CODE);
    headers
}

/// Where Windows maps KUSER_SHARED_DATA, the page of system facts every
/// process can read (installers read the Windows version from it).
pub const SHARED_USER_DATA: u32 = 0x7FFE_0000;

/// KUSER_SHARED_DATA for a Windows version: NtBuildNumber (0x260),
/// NtProductType (0x264, a workstation) and that it is valid (0x268),
/// NtMajorVersion and NtMinorVersion (0x26C, 0x270), the system root
/// (0x30) and the physical page count (0x2E8), on an x64 machine.
pub fn shared_user_data(major: u32, minor: u32, build: u32) -> Vec<u8> {
    shared_user_data_for(super::pe::IMAGE_FILE_MACHINE_AMD64, major, minor, build)
}

/// KUSER_SHARED_DATA on a `machine` (0x8664 or 0xAA64): ImageNumberLow
/// and ImageNumberHigh (0x2C, 0x2E) are the machine's own. NSIS's
/// `IsNativeAMD64` reads ImageNumberHigh when IsWow64Process2 is not to be
/// had; Firefox's 32-bit stub installer installs 64-bit Firefox only when
/// it says x64 (#146). NativeProcessorArchitecture and ProcessorFeatures
/// are the machine's too ([`machine_features`]; the aarch64 kernel puts
/// its processor's in with `processor::put_in_shared_user_data`).
pub fn shared_user_data_for(machine: u16, major: u32, minor: u32, build: u32) -> Vec<u8> {
    let mut page = vec![0u8; 0x1000];
    page[0x2C..0x2E].copy_from_slice(&machine.to_le_bytes());
    page[0x2E..0x30].copy_from_slice(&machine.to_le_bytes());
    let arm64 = machine == super::pe::IMAGE_FILE_MACHINE_ARM64;
    let features = machine_features(arm64.then(super::processor::ArmRegisters::default).as_ref());
    super::processor::put_in_shared_user_data(&mut page, if arm64 { 12 } else { 9 }, features);
    let mut put = |offset: usize, value: u32| page[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    put(0x260, build);
    put(0x264, 1);
    put(0x26C, major);
    put(0x270, minor);
    put(0x2E8, 0x8_0000); // 2 GiB of 4 KiB pages
    page[0x268] = 1;
    for (i, unit) in "C:\\WINDOWS".encode_utf16().enumerate() {
        page[0x30 + 2 * i..0x32 + 2 * i].copy_from_slice(&unit.to_le_bytes());
    }
    crate::shared_clock::write_to_slice(&mut page, crate::shared_clock::SharedClockValues::host_now());
    page
}

/// KUSER_SHARED_DATA's ProcessorFeatures: on x64 Windows what
/// IsProcessorFeaturePresent says, the machine's processor's
/// ([`x64_features`](super::x64_features), #2704); on Windows on ARM the
/// ARM64 processor's (`arm`) with the x86 ones its emulation offers,
/// whatever the program (testdata/arch1339-windows.txt).
pub fn machine_features(arm: Option<&super::processor::ArmRegisters>) -> u128 {
    match arm {
        Some(arm) => super::processor::x86_features(crate::x86emu::default_cpuid(1, 0)) | arm.features(),
        None => super::x64_features::x64_features().into(),
    }
}

/// NTDLL's headers, for programs that read their own module list or look
/// functions up in its export table (filled by `win32::nt::ntdll_exports`).
pub fn ntdll_headers() -> Vec<u8> {
    ntdll_headers_for(super::pe::IMAGE_FILE_MACHINE_AMD64)
}

/// NTDLL's headers for a 64-bit `machine` (`0x8664` or `0xAA64`).
pub fn ntdll_headers_for(machine: u16) -> Vec<u8> {
    image_headers_for(machine, NTDLL_HANDLE, NTDLL_SIZE)
}

/// KERNEL32's headers in a 64-bit process (its export table is filled by
/// `win32::nt::ntdll_exports`).
pub fn kernel32_headers() -> Vec<u8> {
    kernel32_headers_for(super::pe::IMAGE_FILE_MACHINE_AMD64)
}

/// KERNEL32's headers for a 64-bit `machine` (`0x8664` or `0xAA64`).
pub fn kernel32_headers_for(machine: u16) -> Vec<u8> {
    image_headers_for(machine, KERNEL32_HANDLE64, KERNEL32_SIZE64)
}

/// The images of the subsystem's DLLs an x64 process has from its
/// start, each (base, size, headers): NTDLL's, KERNEL32's, KERNELBASE's,
/// win32u's, USER32's and COMCTL32's.
pub fn system_images64() -> [(u32, u32, Vec<u8>); 6] {
    system_images64_for(super::pe::IMAGE_FILE_MACHINE_AMD64)
}

/// The images of the subsystem's DLLs a 64-bit process of `machine` has
/// from its start, each (base, size, headers): NTDLL's, KERNEL32's,
/// KERNELBASE's, win32u's, USER32's and COMCTL32's ([`comctl32`]).
pub fn system_images64_for(machine: u16) -> [(u32, u32, Vec<u8>); 6] {
    let mut kernelbase = image_headers_for(machine, KERNELBASE_HANDLE64, KERNELBASE_SIZE64);
    let mut user32 = image_headers_for(machine, USER32_HANDLE64, USER_IMAGE_SIZE64);
    if machine == super::pe::IMAGE_FILE_MACHINE_AMD64 {
        kernelbase.resize(RAISE_RETURN64 as usize, 0);
        kernelbase.extend_from_slice(&RAISE_EXCEPTION_RETURN64);
        user32 = user32_image(user32);
    } else {
        kernelbase = raise_arm64::kernelbase_image(kernelbase);
    }
    [
        (NTDLL_HANDLE, NTDLL_SIZE, ntdll_headers_for(machine)),
        (KERNEL32_HANDLE64, KERNEL32_SIZE64, kernel32_headers_for(machine)),
        (KERNELBASE_HANDLE64, KERNELBASE_SIZE64, kernelbase),
        (WIN32U_HANDLE64, USER_IMAGE_SIZE64, image_headers_for(machine, WIN32U_HANDLE64, USER_IMAGE_SIZE64)),
        (USER32_HANDLE64, USER_IMAGE_SIZE64, user32),
        (
            comctl32::COMCTL32_HANDLE64,
            comctl32::COMCTL32_SIZE64,
            comctl32::image(image_headers_for(machine, comctl32::COMCTL32_HANDLE64, comctl32::COMCTL32_SIZE64)),
        ),
    ]
}

/// Where an x64 process's KERNELBASE image has the code RaiseException's
/// record and context are at, as on Windows, where both are an address in
/// KERNELBASE (`rtl1445.c` round 5 `r5_kb64`, #1591): `ret`, a leaf with
/// no function table entry, so that a virtual unwind of the context (Rip =
/// [Rsp]) reaches the program's call and a handler continuing it returns
/// there. (An ARM64 process's has the end of a function with a frame at
/// the same place: [`raise_arm64`], #1703.)
pub const RAISE_RETURN64: u32 = 0x7FE0;
/// KERNELBASE's code there: `ret`.
pub const RAISE_EXCEPTION_RETURN64: [u8; 1] = [0xC3];
/// The address of that code ([`RAISE_RETURN64`]).
pub const RAISE_SITE64: u32 = KERNELBASE_HANDLE64 + RAISE_RETURN64;

/// KERNEL32's module handle in a 32-bit process (Windows 95's address).
pub const KERNEL32_HANDLE32: u32 = 0xBFF7_0000;
/// KERNELBASE's module handle in a 32-bit process.
pub const KERNELBASE_HANDLE32: u32 = 0xBE38_0000;
/// The size of each 32-bit system DLL image: a page of headers in one
/// allocation-granularity unit.
pub const SYSTEM_IMAGE32_SIZE: u32 = 0x1_0000;

/// The images of the subsystem's DLLs a 32-bit process has from its start,
/// each (base, size, headers): NTDLL's, KERNEL32's, KERNELBASE's, win32u's,
/// USER32's and COMCTL32's ([`comctl32`]), at the handles GetModuleHandle
/// gives for them. Programs read a module's headers at its handle: 32-bit
/// Firefox's mozglue checks NTDLL's `MZ`/`PE` signatures and SizeOfImage
/// before `main` (#172).
pub fn system_images32() -> [(u32, u32, Vec<u8>); 6] {
    system_images32_for(false)
}

/// The same for a 32-bit process that is large address aware or not:
/// its KERNEL32 and KERNELBASE are elsewhere (`system_handle32`).
pub fn system_images32_for(large_address_aware: bool) -> [(u32, u32, Vec<u8>); 6] {
    [NTDLL_HANDLE, KERNEL32_HANDLE32, KERNELBASE_HANDLE32, WIN32U_HANDLE32, USER32_HANDLE32, comctl32::COMCTL32_HANDLE32].map(|handle| {
        let base = system_handle32(handle, large_address_aware);
        let mut bytes = image_headers32(base, SYSTEM_IMAGE32_SIZE);
        let code: &[u8] = match handle {
            NTDLL_HANDLE => &NTDLL_RAISE_RETURN32,
            KERNELBASE_HANDLE32 => &RAISE_EXCEPTION_RETURN32,
            _ => &[],
        };
        if !code.is_empty() {
            bytes.resize(RAISE_RETURN32 as usize, 0);
            bytes.extend_from_slice(code);
        }
        if handle == USER32_HANDLE32 {
            bytes = user32_image(bytes);
        }
        if handle == comctl32::COMCTL32_HANDLE32 {
            bytes = comctl32::image(bytes);
        }
        (base, SYSTEM_IMAGE32_SIZE, bytes)
    })
}

/// Where a 32-bit process's NTDLL and KERNELBASE images have the code the
/// context of an exception they raise goes on at, as on Windows, where
/// RaiseException's record and context are at an address in KERNELBASE
/// and an exception NTDLL raises about another (STATUS_INVALID_DISPOSITION,
/// STATUS_NONCONTINUABLE_EXCEPTION, ...) at one in NTDLL (`rtl1445.c`
/// round 5, #1564). (Before NTDLL's system-call routine, after its table
/// of services: `win32::nt::exports`.)
pub const RAISE_RETURN32: u32 = 0x7FE0;
/// KERNELBASE's: the end of RaiseException, `leave; ret 0x10`. Its
/// context's frame is RaiseException's (`eh::raise_from_kernelbase`).
pub const RAISE_EXCEPTION_RETURN32: [u8; 4] = [0xC9, 0xC2, 0x10, 0x00];
/// NTDLL's: `ret`, into the exception dispatcher, which goes on with the
/// dispatch the exception was raised from (`eh::raise_status`).
pub const NTDLL_RAISE_RETURN32: [u8; 1] = [0xC3];

/// Where a 32-bit process's system DLLs have their handles (Windows 95's
/// addresses): KERNELBASE's and KERNEL32's images, and the handles of the
/// DLLs the subsystem implements (USER32 at 0xBFF60000, ...).
pub const SYSTEM_SPAN32: core::ops::Range<u32> = 0xBE00_0000..0xC000_0000;

/// Where that span is in a large-address-aware 32-bit process: below 2
/// GiB, so that its upper 2 GiB stay whole for large reservations (32-bit
/// Firefox reserves 1 GiB at once, #250).
pub const SYSTEM_SPAN32_LARGE: u32 = 0x7800_0000;

/// The handle a system DLL with the Windows 95 handle `handle` has in a
/// 32-bit process (moved down for a large-address-aware one, #250).
pub fn system_handle32(handle: u32, large_address_aware: bool) -> u32 {
    if large_address_aware && SYSTEM_SPAN32.contains(&handle) {
        handle - SYSTEM_SPAN32.start + SYSTEM_SPAN32_LARGE
    } else {
        handle
    }
}

/// The Windows 95 handle behind a system DLL's `handle` in a 32-bit
/// process (`system_handle32` undone).
pub fn system_handle32_of(handle: u32, large_address_aware: bool) -> u32 {
    let span = SYSTEM_SPAN32.end - SYSTEM_SPAN32.start;
    if large_address_aware && (SYSTEM_SPAN32_LARGE..SYSTEM_SPAN32_LARGE + span).contains(&handle) {
        handle - SYSTEM_SPAN32_LARGE + SYSTEM_SPAN32.start
    } else {
        handle
    }
}

/// A page of PE32 headers for an i386 DLL image of `size` bytes at `base`
/// (no sections, empty data directories).
fn image_headers32(base: u32, size: u32) -> Vec<u8> {
    let mut headers = vec![0u8; 0x1000];
    headers[0..2].copy_from_slice(b"MZ");
    headers[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    headers[0x80..0x84].copy_from_slice(b"PE\0\0");
    headers[0x84..0x86].copy_from_slice(&super::pe::IMAGE_FILE_MACHINE_I386.to_le_bytes());
    // SizeOfOptionalHeader; a 32-bit-machine executable DLL.
    headers[0x94..0x96].copy_from_slice(&0xE0u16.to_le_bytes());
    headers[0x96..0x98].copy_from_slice(&0x2102u16.to_le_bytes());
    let o = 0x98;
    let mut put = |offset: usize, value: u32| headers[o + offset..o + offset + 4].copy_from_slice(&value.to_le_bytes());
    put(0, 0x10B); // PE32 (the linker version after it stays 0)
    put(28, base);
    put(32, 0x1000); // section alignment
    put(36, 0x200); // file alignment
    put(40, 0x000A); // OS version 10.0
    put(48, 0x000A); // subsystem version 10.0
    put(56, size);
    put(60, 0x400); // size of headers
    put(68, 3); // the console subsystem, as Windows' system DLLs say
    put(92, 16); // data directories
    headers
}

/// Full synthetic NTDLL PE32+ image for x64 (`0x8664`).
pub fn ntdll_image64() -> Vec<u8> {
    ntdll_image64_for(super::pe::IMAGE_FILE_MACHINE_AMD64)
}

/// Full synthetic NTDLL PE32+ image for `machine` (`0x8664` or `0xAA64`).
pub fn ntdll_image64_for(machine: u16) -> Vec<u8> {
    synthetic_image64_for(machine, NTDLL_HANDLE, NTDLL_SIZE, "ntdll.dll", &[])
}

/// Full synthetic KERNEL32 PE32+ image for x64 (`0x8664`) with `exports`.
pub fn kernel32_image64(exports: &[(&str, u64)]) -> Vec<u8> {
    kernel32_image64_for(super::pe::IMAGE_FILE_MACHINE_AMD64, exports)
}

/// Full synthetic KERNEL32 PE32+ image for `machine` (`0x8664` or `0xAA64`)
/// with export stubs jumping to `exports`.
pub fn kernel32_image64_for(machine: u16, exports: &[(&str, u64)]) -> Vec<u8> {
    synthetic_image64_for(machine, KERNEL32_HANDLE64, KERNEL32_SIZE64, "KERNEL32.dll", exports)
}

fn synthetic_image64_for(machine: u16, base: u32, size: u32, dll: &str, exports: &[(&str, u64)]) -> Vec<u8> {
    let mut image = vec![0u8; size as usize];
    let headers = image_headers_for(machine, base, size);
    image[..headers.len()].copy_from_slice(&headers);
    // One mapped section covering [0x1000, size) so PeImage::parse resolves export RVAs.
    image[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
    let sec = 0x98 + 0xF0;
    let span = size.saturating_sub(0x1000);
    image[sec..sec + 8].copy_from_slice(b".text\0\0\0");
    image[sec + 8..sec + 12].copy_from_slice(&span.to_le_bytes());
    image[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes());
    image[sec + 16..sec + 20].copy_from_slice(&span.to_le_bytes());
    image[sec + 20..sec + 24].copy_from_slice(&0x1000u32.to_le_bytes());
    image[sec + 36..sec + 40].copy_from_slice(&0x6000_0020u32.to_le_bytes());

    if exports.is_empty() {
        return image;
    }

    let mut sorted: Vec<(&str, u64)> = exports.to_vec();
    sorted.sort_unstable_by_key(|&(name, _)| name);
    sorted.dedup_by_key(|entry| entry.0);

    let count = sorted.len() as u32;
    let directory = 0x1000u32;
    let functions = directory + 40;
    let name_table = functions + 4 * count;
    let ordinals = name_table + 4 * count;
    let mut strings = ordinals + 2 * count;
    let dll_name = strings;
    let put = |image: &mut Vec<u8>, at: u32, bytes: &[u8]| {
        let at = at as usize;
        image[at..at + bytes.len()].copy_from_slice(bytes);
    };
    put(&mut image, dll_name, dll.as_bytes());
    image[(dll_name as usize) + dll.len()] = 0;
    strings += dll.len() as u32 + 1;

    let arm64 = machine == super::pe::IMAGE_FILE_MACHINE_ARM64;
    let stride = if arm64 { 16u32 } else { 32u32 };
    for (index, &(name, target)) in sorted.iter().enumerate() {
        let idx = index as u32;
        let stub = 0x8000 + idx * stride;
        if arm64 {
            // ldr x16, #8; br x16; .quad target
            put(&mut image, stub, &0x5800_0050u32.to_le_bytes());
            put(&mut image, stub + 4, &0xD61F_0200u32.to_le_bytes());
            put(&mut image, stub + 8, &target.to_le_bytes());
        } else {
            // jmp [rip+0]; .quad target, int3-padded
            let mut code = vec![0xFF, 0x25, 0, 0, 0, 0];
            code.extend_from_slice(&target.to_le_bytes());
            code.resize(stride as usize, 0xCC);
            put(&mut image, stub, &code);
        }
        put(&mut image, functions + 4 * idx, &stub.to_le_bytes());
        put(&mut image, name_table + 4 * idx, &strings.to_le_bytes());
        put(&mut image, ordinals + 2 * idx, &(idx as u16).to_le_bytes());
        put(&mut image, strings, name.as_bytes());
        image[(strings as usize) + name.len()] = 0;
        strings += name.len() as u32 + 1;
    }

    for (slot, value) in [0u32, 0, 0, dll_name, 1, count, count, functions, name_table, ordinals]
        .into_iter()
        .enumerate()
    {
        put(&mut image, directory + (slot as u32) * 4, &value.to_le_bytes());
    }
    put(&mut image, 0x98 + 112, &directory.to_le_bytes());
    put(&mut image, 0x98 + 116, &(strings - directory).to_le_bytes());
    image
}

/// A page of PE32+ headers for a DLL image of `size` bytes at `base`
/// (a DLL, `machine`, no sections; the export directory is filled in later).
fn image_headers_for(machine: u16, base: u32, size: u32) -> Vec<u8> {
    let mut headers = vec![0u8; 0x1000];
    headers[0..2].copy_from_slice(b"MZ");
    headers[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    headers[0x80..0x84].copy_from_slice(b"PE\0\0");
    headers[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
    headers[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes());
    headers[0x96..0x98].copy_from_slice(&0x2022u16.to_le_bytes());
    let o = 0x98;
    headers[o..o + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
    headers[o + 24..o + 32].copy_from_slice(&(base as u64).to_le_bytes());
    headers[o + 32..o + 36].copy_from_slice(&0x1000u32.to_le_bytes());
    headers[o + 36..o + 40].copy_from_slice(&0x200u32.to_le_bytes());
    headers[o + 56..o + 60].copy_from_slice(&size.to_le_bytes());
    headers[o + 60..o + 64].copy_from_slice(&0x200u32.to_le_bytes());
    headers[o + 108..o + 112].copy_from_slice(&16u32.to_le_bytes());
    headers
}

/// Where a 64-bit process's memory backed by memory of its own (views of
/// sections) goes: below its pool, so its CPUs keep the pool whole.
pub const SEPARATE_BASE: u32 = 0x2000_0000;
/// The start of a 64-bit process's memory pool, which runs up to NTDLL
/// (the upper half stays free for large reservations: a JIT's 2 GiB).
pub const POOL_BASE: u32 = 0x4000_0000;

/// The end (exclusive) of the address space a process's memory may be
/// placed in: 64-bit processes' low 4 GiB; a 32-bit one marked
/// IMAGE_FILE_LARGE_ADDRESS_AWARE has 4 GiB too, as under WOW64 (#250);
/// any other 32-bit one 3 GiB (its addresses OTW picks itself stay below
/// `THUNK_BASE`, under 2 GiB, as Windows gives it).
pub fn user_end(x64: bool, large_address_aware: bool) -> u64 {
    if x64 || large_address_aware {
        0xFFFF_0000
    } else {
        0xC000_0000
    }
}

/// Where a large-address-aware 32-bit process's memory goes once there is
/// no room below the thunks: from 2 GiB up to `user_end` (#250; 32-bit
/// Firefox reserves 1 GiB at once).
pub const LARGE_ADDRESS_START: u64 = 0x8000_0000;

/// A free place for `size` bytes in a 32-bit process, at `from` or above,
/// with `reserved` taken: below `low_end` (the thunks), and for a
/// large-address-aware process then from `LARGE_ADDRESS_START` up to its
/// end (#250).
pub fn first_free32(reserved: &[(u64, u64)], from: u64, size: u64, low_end: u64, large_address_aware: bool) -> Option<u64> {
    first_free(reserved, from, size, low_end).or_else(|| {
        large_address_aware.then(|| first_free(reserved, from.max(LARGE_ADDRESS_START), size, user_end(false, true))).flatten()
    })
}

/// The first place from `from` where `size` bytes overlap none of the
/// `reserved` ranges `[start, end)` and end by `limit`: `from` itself, else
/// the next 64 KiB boundary after the ranges in the way.
///
/// The ranges are looked at in address order, each once: the bare-metal
/// kernel looked through all of them again after each one it stepped over,
/// and with a few thousand (VLC's thread stacks) a CreateThread took 5-8
/// ms of the process's lock (#220).
pub fn first_free(reserved: &[(u64, u64)], from: u64, size: u64, limit: u64) -> Option<u64> {
    let mut ranges: Vec<(u64, u64)> = reserved.iter().copied().filter(|&(s, e)| s < e && e > from).collect();
    ranges.sort_unstable();
    // The highest end of the ranges so far, for each prefix of them.
    let mut highest = Vec::with_capacity(ranges.len() + 1);
    highest.push(0u64);
    for &(_, end) in &ranges {
        highest.push(end.max(*highest.last().unwrap_or(&0)));
    }
    let mut start = from;
    loop {
        let end = start.checked_add(size)?;
        if end > limit {
            return None;
        }
        // Of the ranges starting before `end`, the one ending last: in the
        // way if it ends after `start`.
        let before = ranges.partition_point(|&(s, _)| s < end);
        let last = highest[before];
        if last <= start {
            return Some(start);
        }
        start = last.checked_add(0xFFFF)? & !0xFFFF;
    }
}

/// Whether the `len` bytes at `address` are memory a program may have:
/// they end by `end` (where its part of the address space ends: 4 GiB
/// for a 32-bit program) and every page of them is there or can be
/// brought in (`page`, asked from the first page up, and not past the
/// first it refuses). What reads and writes of a program's memory ask
/// before they make a buffer of `len` bytes: a length a program got
/// wrong, gigabytes, then fails the call as Windows fails it, instead of
/// the kernel running out of memory for the buffer (#336).
pub fn range_usable(address: u64, len: usize, end: u64, mut page: impl FnMut(u64) -> bool) -> bool {
    let Some(last) = address.checked_add(len as u64) else { return false };
    if last > end {
        return false;
    }
    let mut at = address & !0xFFF;
    while at < last {
        if !page(at) {
            return false;
        }
        at += 0x1000;
    }
    true
}

/// More heap for 64-bit processes, whose programs allocate far more. (Not
/// at the pool's start: a program linked without relocations at
/// 0x1_4000_0000, MinGW's default, is mapped at 0x4000_0000 too, #129.)
pub const HEAP64_EXTRA_BASE: u32 = 0x5000_0000;
pub const HEAP64_EXTRA_SIZE: u32 = 0x1000_0000;

/// Memory several processes map (a section backed by the paging file):
/// page-aligned host memory that each process's CPU maps directly, so what
/// one writes the others see at once.
pub struct SharedMemory {
    pointer: *mut u8,
    size: usize,
}

#[cfg(all(feature = "std", unix))]
pub mod live;
pub mod comctl32;
pub mod raise_arm64;

/// How much of the host memory at `pointer` (`size` bytes, a block
/// [`live::blocks`] lists) the host holds pages for.
#[cfg(all(feature = "std", unix))]
pub fn resident_at(pointer: usize, size: usize) -> usize {
    let block = SharedMemory { pointer: pointer as *mut u8, size };
    let resident = block.resident(0, size);
    // Not this value's to unmap.
    core::mem::forget(block);
    resident
}

// SAFETY: the bytes are only reached through guest mappings and raw
// copies; like memory shared between Windows processes, it is up to the
// programs to synchronise.
unsafe impl Send for SharedMemory {}
unsafe impl Sync for SharedMemory {}

#[cfg(all(feature = "std", unix))]
fn host_page_size() -> usize {
    static PAGE_SIZE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *PAGE_SIZE.get_or_init(|| {
        // SAFETY: reading _SC_PAGESIZE has no preconditions.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if size > 0 && (size as usize).is_power_of_two() {
            size as usize
        } else {
            0x1000
        }
    })
}

impl SharedMemory {
    /// `size` zeroed bytes, rounded up to whole pages (reserved from the
    /// host lazily: untouched pages cost nothing).
    pub fn new(size: usize) -> Option<std::sync::Arc<Self>> {
        let size = (size.max(1) + 0xFFF) & !0xFFF;
        // Without mmap (bare metal, or a Windows host): a zeroed allocation.
        #[cfg(not(all(feature = "std", unix)))]
        {
            let layout = core::alloc::Layout::from_size_align(size, 0x1000).ok()?;
            // SAFETY: a fresh zeroed allocation, owned by this value.
            let pointer = unsafe { alloc::alloc::alloc_zeroed(layout) };
            return (!pointer.is_null()).then(|| std::sync::Arc::new(Self { pointer, size }));
        }
        #[cfg(all(feature = "std", target_os = "linux"))]
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE;
        #[cfg(all(feature = "std", unix, not(target_os = "linux")))]
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
        // SAFETY: an anonymous private mapping, owned by this value.
        #[cfg(all(feature = "std", unix))]
        let pointer = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                flags,
                -1,
                0,
            )
        };
        #[cfg(all(feature = "std", unix))]
        return (pointer != libc::MAP_FAILED).then(|| {
            live::add(pointer as *mut u8, size);
            std::sync::Arc::new(Self { pointer: pointer as *mut u8, size })
        });
    }

    pub fn len(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// The host address of byte `offset`.
    pub fn pointer(&self, offset: usize) -> *mut u8 {
        // SAFETY: callers keep offsets inside the allocation.
        unsafe { self.pointer.add(offset.min(self.size)) }
    }

    /// A copy of `len` bytes from `offset`.
    pub fn read(&self, offset: usize, len: usize) -> Vec<u8> {
        let end = (offset + len).min(self.size);
        let start = offset.min(end);
        // SAFETY: the range is inside the allocation.
        unsafe { std::slice::from_raw_parts(self.pointer.add(start), end - start).to_vec() }
    }

    /// Copy `bytes` in at `offset`, as a process with a view of it writes
    /// (what falls past the end is dropped).
    pub fn write_at(&self, offset: usize, bytes: &[u8]) {
        let end = offset.saturating_add(bytes.len()).min(self.size);
        let start = offset.min(end);
        // SAFETY: the range is inside the allocation; views write it the
        // same way, through raw pointers.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.pointer.add(start), end - start) };
    }

    /// Zero `len` bytes from `offset` (whole pages are given back to the
    /// host, which hands out zero pages again).
    pub fn zero(&self, offset: usize, len: usize) {
        let end = offset.saturating_add(len).min(self.size);
        let start = offset.min(end);
        #[cfg(all(feature = "std", unix))]
        let mask = host_page_size() - 1;
        #[cfg(all(feature = "std", unix))]
        let page_start = (start + mask) & !mask;
        #[cfg(all(feature = "std", unix))]
        let page_end = end & !mask;
        // SAFETY: inside the allocation; `page_start..page_end` is aligned
        // to the host page size because `mmap` returns a host-page-aligned base.
        unsafe {
            #[cfg(not(all(feature = "std", unix)))]
            std::ptr::write_bytes(self.pointer.add(start), 0, end - start);
            #[cfg(all(feature = "std", unix))]
            if page_end > page_start {
                std::ptr::write_bytes(self.pointer.add(start), 0, page_start - start);
                #[cfg(target_os = "linux")]
                libc::madvise(self.pointer.add(page_start) as *mut libc::c_void, page_end - page_start, libc::MADV_DONTNEED);
                #[cfg(not(target_os = "linux"))]
                {
                    // On macOS/BSD, MADV_DONTNEED does not zero anonymous private
                    // pages; replacing the span via MAP_FIXED reclaims physical
                    // backing and guarantees fresh zero-filled pages.
                    let mapped = libc::mmap(
                        self.pointer.add(page_start) as *mut libc::c_void,
                        page_end - page_start,
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_FIXED,
                        -1,
                        0,
                    );
                    if mapped == libc::MAP_FAILED {
                        std::ptr::write_bytes(self.pointer.add(page_start), 0, page_end - page_start);
                    }
                }
                std::ptr::write_bytes(self.pointer.add(page_end), 0, end - page_end);
            } else {
                std::ptr::write_bytes(self.pointer.add(start), 0, end - start);
            }
        }
    }

    /// How many of the bytes in `[offset, offset + len)` the host holds
    /// pages for (#2208): on a Unix host the pages touched and not given
    /// back; elsewhere (an allocation made whole) all of them.
    pub fn resident(&self, offset: usize, len: usize) -> usize {
        let end = offset.saturating_add(len).min(self.size);
        let start = offset.min(end);
        #[cfg(all(feature = "std", unix))]
        {
            let page = host_page_size();
            let first = start & !(page - 1);
            let last = (end + page - 1) & !(page - 1);
            if last <= first {
                return 0;
            }
            let mut flags = vec![0u8; (last - first) / page];
            // SAFETY: the range is inside this mapping (its base is page
            // aligned), and `flags` has a byte per page of it.
            let done = unsafe { libc::mincore(self.pointer.add(first) as *mut libc::c_void, last - first, flags.as_mut_ptr() as *mut _) };
            if done != 0 {
                return end - start;
            }
            let pages = flags.iter().filter(|&&f| f & 1 != 0).count();
            return (pages * page).min(end - start);
        }
        #[cfg(not(all(feature = "std", unix)))]
        {
            end - start
        }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // SAFETY: mapped (allocated) in `new` with this size.
        #[cfg(all(feature = "std", unix))]
        live::remove(self.pointer);
        #[cfg(all(feature = "std", unix))]
        unsafe {
            libc::munmap(self.pointer as *mut libc::c_void, self.size)
        };
        #[cfg(not(all(feature = "std", unix)))]
        unsafe {
            alloc::alloc::dealloc(self.pointer, core::alloc::Layout::from_size_align_unchecked(self.size, 0x1000))
        };
    }
}

/// Pages several processes map copy-on-write: a big DLL's laid-out image
/// (every Firefox process loads the same 181 MB xul.dll at the same base),
/// a read-only view of a file (Firefox's 50 MB omni.ja). Each page is an
/// allocation of its own, so no large contiguous block is needed, and a
/// page a process writes becomes a private copy (the runner's part).
///
/// Made [`SharedPages::lazy`], its pages are filled from a [`PageSource`]
/// when first asked for ([`SharedPages::page`]: the bare-metal kernel's
/// page fault, or the kernel reading the process's memory), a run of
/// [`FILL_RUN`] pages at a time (#1952, #1953): a cold Firefox start read
/// all of xul.dll and of its omni.ja archives, 275 MB, of which it
/// touches a part.
pub struct SharedPages {
    /// Each page's memory, null while not filled.
    pages: Vec<core::sync::atomic::AtomicPtr<u8>>,
    /// Where pages not filled yet come from (none: all made at once).
    source: Option<Box<dyn PageSource>>,
    /// Held while a run is filled (processes share the pages).
    filling: std::sync::Mutex<()>,
}

/// What fills the pages of [`SharedPages::lazy`]: an image laid out from
/// its file, or a part of a file.
pub trait PageSource: Send + Sync {
    /// Fill `out` (zeroed, whole pages) with the bytes from `offset` of the
    /// range. False when they cannot be read (the file's drive failed).
    fn fill(&self, offset: usize, out: &mut [u8]) -> bool;
}

/// The pages filled at once when one of [`SharedPages::lazy`] is first
/// asked for: the run of this many (aligned) it is in, 64 KiB, so that a
/// program reading on through its code or a file faults once a run.
pub const FILL_RUN: usize = 16;

// SAFETY: a page is written only while being filled, before any process
// maps it or anyone reads it (published through its pointer); afterwards
// it is only read (a write copies).
unsafe impl Send for SharedPages {}
unsafe impl Sync for SharedPages {}

const PAGE_LAYOUT: core::alloc::Layout = match core::alloc::Layout::from_size_align(0x1000, 0x1000) {
    Ok(layout) => layout,
    Err(_) => panic!("page layout"),
};

impl SharedPages {
    /// Zeroed pages for `size` bytes; None (nothing kept) when memory runs
    /// out.
    pub fn new(size: usize) -> Option<Self> {
        let mut pages = Self::lazy_from(size, None)?;
        let _may_be_refused = crate::contain::fallible();
        for slot in &mut pages.pages {
            // SAFETY: a page-sized, page-aligned layout.
            let page = unsafe { alloc::alloc::alloc_zeroed(PAGE_LAYOUT) };
            if page.is_null() {
                return None; // `pages` frees what was made
            }
            *slot.get_mut() = page;
        }
        Some(pages)
    }

    /// Pages for `size` bytes, each filled from `source` when first asked
    /// for. None when there is no memory for the list of them.
    pub fn lazy(size: usize, source: Box<dyn PageSource>) -> Option<Self> {
        Self::lazy_from(size, Some(source))
    }

    fn lazy_from(size: usize, source: Option<Box<dyn PageSource>>) -> Option<Self> {
        let count = size.div_ceil(0x1000);
        let mut pages = Vec::new();
        let _may_be_refused = crate::contain::fallible();
        pages.try_reserve_exact(count).ok()?;
        pages.resize_with(count, || core::sync::atomic::AtomicPtr::new(core::ptr::null_mut()));
        Some(Self { pages, source, filling: std::sync::Mutex::new(()) })
    }

    /// The size in bytes (whole pages).
    pub fn len(&self) -> usize {
        self.pages.len() * 0x1000
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    /// Whether its pages are filled when first asked for.
    pub fn is_lazy(&self) -> bool {
        self.source.is_some()
    }

    /// Page `index`'s memory if it is filled.
    pub fn filled(&self, index: usize) -> Option<*mut u8> {
        let page = self.pages.get(index)?.load(core::sync::atomic::Ordering::Acquire);
        (!page.is_null()).then_some(page)
    }

    /// The pages filled with page `index` ([`FILL_RUN`] of them, aligned).
    pub fn run_of(&self, index: usize) -> core::ops::Range<usize> {
        let start = index - index % FILL_RUN;
        start..(start + FILL_RUN).min(self.pages.len())
    }

    /// Page `index`'s memory, filled first (with the rest of its run) if it
    /// is not. None past the end, when its bytes cannot be read or no
    /// memory is left for them.
    pub fn page(&self, index: usize) -> Option<*mut u8> {
        if let Some(page) = self.filled(index) {
            return Some(page);
        }
        let source = self.source.as_ref()?;
        if index >= self.pages.len() {
            return None;
        }
        let _filling = self.filling.lock().unwrap_or_else(|p| p.into_inner());
        // (Another process may have filled it meanwhile.)
        if let Some(page) = self.filled(index) {
            return Some(page);
        }
        let run = self.run_of(index);
        let mut bytes = Vec::new();
        let _may_be_refused = crate::contain::fallible();
        bytes.try_reserve_exact(run.len() * 0x1000).ok()?;
        bytes.resize(run.len() * 0x1000, 0);
        // (Read where the touches are, nothing ahead of them: #1973.)
        let paging = std::paging_in();
        if !source.fill(run.start * 0x1000, &mut bytes) {
            return None;
        }
        drop(paging);
        for (i, chunk) in run.clone().zip(bytes.chunks_exact(0x1000)) {
            if self.filled(i).is_some() {
                continue;
            }
            // SAFETY: a page-sized, page-aligned layout.
            let page = unsafe { alloc::alloc::alloc(PAGE_LAYOUT) };
            if page.is_null() {
                break;
            }
            // SAFETY: a fresh page, no one else's yet.
            unsafe { core::ptr::copy_nonoverlapping(chunk.as_ptr(), page, 0x1000) };
            self.pages[i].store(page, core::sync::atomic::Ordering::Release);
        }
        self.filled(index)
    }

    /// How many of its pages are filled.
    pub fn filled_count(&self) -> usize {
        (0..self.pages.len()).filter(|&i| self.filled(i).is_some()).count()
    }

    /// Copy `bytes` in from `offset` (while being filled); what falls past
    /// the end is dropped.
    pub fn write(&mut self, offset: usize, bytes: &[u8]) {
        let mut done = 0;
        while done < bytes.len() && offset + done < self.len() {
            let at = offset + done;
            let n = (bytes.len() - done).min(0x1000 - at % 0x1000);
            let Some(page) = self.page(at / 0x1000) else { return };
            // SAFETY: inside page `at / 0x1000`, which this value owns
            // (and, being changed, no process maps yet).
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), page.add(at % 0x1000), n) };
            done += n;
        }
    }

    /// Fill `out` from `offset`, the pages filled first. False past the
    /// end, or when a page cannot be filled.
    pub fn copy(&self, offset: usize, out: &mut [u8]) -> bool {
        let mut done = 0;
        while done < out.len() {
            let at = offset + done;
            let n = (out.len() - done).min(0x1000 - at % 0x1000);
            let Some(page) = self.page(at / 0x1000) else { return false };
            // SAFETY: inside page `at / 0x1000`.
            unsafe { core::ptr::copy_nonoverlapping(page.add(at % 0x1000), out.as_mut_ptr().add(done), n) };
            done += n;
        }
        true
    }

    /// A copy of `len` bytes from `offset` (zeros past the end, and where
    /// a page cannot be filled), the pages filled first.
    pub fn read(&self, offset: usize, len: usize) -> Vec<u8> {
        let mut out = vec![0u8; len];
        let mut done = 0;
        while done < len && offset + done < self.len() {
            let at = offset + done;
            let n = (len - done).min(0x1000 - at % 0x1000);
            if let Some(page) = self.page(at / 0x1000) {
                // SAFETY: inside page `at / 0x1000`.
                unsafe { core::ptr::copy_nonoverlapping(page.add(at % 0x1000), out.as_mut_ptr().add(done), n) };
            }
            done += n;
        }
        out
    }
}

impl Drop for SharedPages {
    fn drop(&mut self) {
        for page in &mut self.pages {
            let page = *page.get_mut();
            if !page.is_null() {
                // SAFETY: allocated in `new` or `page` with this layout.
                unsafe { alloc::alloc::dealloc(page, PAGE_LAYOUT) };
            }
        }
    }
}

/// Lets `SharedPages` be filled through the code that writes images into
/// a process (`loader::map_image_into`): addresses from `base`.
pub struct FillPages<'a> {
    pub pages: &'a mut SharedPages,
    pub base: u32,
}

impl GuestMemory for FillPages<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        let offset = va.checked_sub(self.base)? as usize;
        (offset + len <= self.pages.len()).then(|| self.pages.read(offset, len))
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        let offset = va.checked_sub(self.base)? as usize;
        if offset + bytes.len() > self.pages.len() {
            return None;
        }
        self.pages.write(offset, bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

/// The shared pages made under `key` while some process still maps them,
/// else those `make` makes (kept under `key` while mapped). None when
/// `make` fails.
pub fn shared_pages(key: &str, make: impl FnOnce() -> Option<SharedPages>) -> Option<std::sync::Arc<SharedPages>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeMap<String, std::sync::Weak<SharedPages>>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(pages) = cache.lock().unwrap_or_else(|p| p.into_inner()).get(key).and_then(std::sync::Weak::upgrade) {
        return Some(pages);
    }
    let pages = std::sync::Arc::new(make()?);
    let mut cache = cache.lock().unwrap_or_else(|p| p.into_inner());
    cache.retain(|_, weak| weak.strong_count() > 0);
    cache.insert(key.to_owned(), std::sync::Arc::downgrade(&pages));
    Some(pages)
}

/// How a process with nothing to do waits: the subsystem may wake it
/// early when another process does something it may wait for.
static IDLE_WAIT: std::sync::OnceLock<fn(std::time::Duration)> = std::sync::OnceLock::new();

pub fn set_idle_wait(wait: fn(std::time::Duration)) {
    let _ = IDLE_WAIT.set(wait);
}

/// Wait up to `timeout` with nothing to do.
pub fn idle_wait(timeout: std::time::Duration) {
    super::lock::unlocked(|| match IDLE_WAIT.get() {
        Some(wait) => wait(timeout),
        None => std::thread::sleep(timeout),
    })
}

/// Interrupt guest CPUs of `pid` at the next instruction boundary so an
/// external event queued for the process can be serviced immediately.
pub fn interrupt_process(pid: u32) {
    #[cfg(feature = "emulator")]
    super::space::interrupt_process(pid);
    #[cfg(not(feature = "emulator"))]
    let _ = pid;
}

/// What became of a thread given the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadRun {
    /// It waits again.
    Waiting,
    /// It ended with this exit code.
    Exited(u32),
}

/// For tests: `bytes.len()` bytes of memory at `base` and none elsewhere,
/// noting the most written in one go (a buffer of OTW's that size).
#[cfg(any(test, feature = "testing"))]
pub struct TestWindow {
    pub base: u32,
    pub bytes: Vec<u8>,
    pub largest: usize,
}

#[cfg(any(test, feature = "testing"))]
impl TestWindow {
    pub fn new(base: u32, len: usize) -> Self {
        Self { base, bytes: vec![0; len], largest: 0 }
    }
}

#[cfg(any(test, feature = "testing"))]
impl GuestMemory for TestWindow {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        let start = va.checked_sub(self.base)? as usize;
        self.bytes.get(start..start.checked_add(len)?).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.largest = self.largest.max(bytes.len());
        let start = va.checked_sub(self.base)? as usize;
        self.bytes.get_mut(start..start.checked_add(bytes.len())?)?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

/// The piece `GuestMemory::fill_bytes_at` writes at a time: 64 KiB.
pub const FILL_PIECE: usize = 64 << 10;

/// An x87 80-bit extended value (ST0 as `FSTP TBYTE` stores it: the 64-bit
/// significand with its integer bit, then the sign and 15-bit exponent)
/// as the nearest double, rounded as `FSTP QWORD` rounds it by default (to
/// nearest, ties to even): what a 32-bit function returning `float` or
/// `double` left on the x87 stack ([`GuestMemory::call_guest_float`]).
pub fn f80_to_f64(bytes: [u8; 10]) -> f64 {
    let mantissa = u64::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7]]);
    let top = u16::from_le_bytes([bytes[8], bytes[9]]);
    let sign = u64::from(top >> 15) << 63;
    let exponent = i32::from(top & 0x7FFF);
    if exponent == 0x7FFF {
        // Infinity (no fraction under the integer bit), or a NaN (quiet,
        // its payload's top bits kept).
        let fraction = mantissa << 1;
        return f64::from_bits(sign | 0x7FF0_0000_0000_0000 | if fraction == 0 { 0 } else { 0x0008_0000_0000_0000 | fraction >> 12 });
    }
    if mantissa == 0 {
        return f64::from_bits(sign);
    }
    // value = mantissa * 2^(exponent - 16383 - 63) (a denormal's exponent
    // counts as 1), normalized so that bit 63 is set.
    let shifted = mantissa.leading_zeros() as i32;
    let m = mantissa << shifted;
    let e = exponent.max(1) - 16383 - 63 - shifted;
    // The significand bits a double keeps: 53, fewer as a subnormal.
    let lead = e + 63;
    let keep = if lead >= -1022 { 53 } else { 53 - (-1022 - lead) };
    let drop = (64 - keep) as u32;
    let wide = u128::from(m);
    let mut q = if drop >= 128 { 0 } else { wide >> drop };
    if drop < 128 {
        let rest = wide & ((1u128 << drop) - 1);
        let half = 1u128 << (drop - 1);
        if rest > half || rest == half && q & 1 == 1 {
            q += 1;
        }
    }
    // q * 2^(e + drop): exact (2^1024 rounds to infinity), or infinity
    // past the largest double's exponent.
    let scale = e + drop as i32;
    let pow2 = |k: i32| if k >= -1022 { f64::from_bits(((k + 1023) as u64) << 52) } else { f64::from_bits(1u64 << (k + 1074)) };
    let magnitude = if lead > 1023 { f64::INFINITY } else { q as f64 * pow2(scale) };
    f64::from_bits(sign | magnitude.to_bits())
}

/// A call's arguments as AAPCS64 places them
/// ([`GuestMemory::call_guest_float`]): the integer ones (X0-X7, then the
/// stack) and the floating-point ones (V0-V7), each in its order.
pub fn split_arm64_args(args: &[u64], floats: &[bool]) -> (Vec<u64>, Vec<u64>) {
    let mut integers = Vec::with_capacity(args.len());
    let mut vectors = Vec::new();
    for (index, &arg) in args.iter().enumerate() {
        if floats.get(index).copied().unwrap_or(false) {
            vectors.push(arg);
        } else {
            integers.push(arg);
        }
    }
    (integers, vectors)
}

/// What a program may do with a page of its memory, as its page tables say
/// (`GuestMemory::set_page_access`, #1408).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageAccess {
    /// Read and write (as every page is until told otherwise).
    ReadWrite,
    /// Read only: a write faults.
    ReadOnly,
    /// Neither: any access faults.
    NoAccess,
}

/// Minimal guest-memory view available to API handlers.
pub trait GuestMemory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>>;
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()>;
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()>;

    fn read_u32(&mut self, va: u32) -> Option<u32> {
        let bytes = self.read_bytes(va, 4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn read_u64(&mut self, va: u32) -> Option<u64> {
        let bytes = self.read_bytes(va, 8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    }

    fn write_u64(&mut self, va: u32, value: u64) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }

    /// Replace the 32-bit value at `va` with `new` if it is `current`, at
    /// once for program code running on other CPUs too (locks the program
    /// takes without system calls, see win32/native.rs): `Ok` with the old
    /// value, or `Err` with the value found.
    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        let found = self.read_u32(va)?;
        if found != current {
            return Some(Err(found));
        }
        self.write_u32(va, new)?;
        Some(Ok(found))
    }

    /// Change the 32-bit value at `va` with `change` (at once, as
    /// `compare_exchange_u32`); returns the old value.
    fn update_u32(&mut self, va: u32, change: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
        let mut current = self.read_u32(va)?;
        loop {
            match self.compare_exchange_u32(va, current, change(current))? {
                Ok(old) => return Some(old),
                Err(found) => current = found,
            }
        }
    }

    /// `compare_exchange_u32` at a full 64-bit address (#1982): a 64-bit
    /// program's lock above 4 GiB (Chromium's critical sections and
    /// condition variables in its heap), at once as the 32-bit form is on
    /// memories that implement it so. Below 4 GiB it is that form.
    fn compare_exchange_u32_at(&mut self, va: u64, current: u32, new: u32) -> Option<Result<u32, u32>> {
        if let Ok(low) = u32::try_from(va) {
            return self.compare_exchange_u32(low, current, new);
        }
        let found = u32::from_le_bytes(self.read_bytes_at(va, 4)?.try_into().ok()?);
        if found != current {
            return Some(Err(found));
        }
        self.write_bytes_at(va, &new.to_le_bytes())?;
        Some(Ok(found))
    }

    /// The size of a pointer (and of handles and `*_PTR` values) in the
    /// process: 8 in a 64-bit one.
    fn ptr_size(&self) -> u32 {
        4
    }

    /// Read a pointer-sized value.
    fn read_ptr(&mut self, va: u32) -> Option<u64> {
        if self.ptr_size() == 8 {
            self.read_u64(va)
        } else {
            self.read_u32(va).map(u64::from)
        }
    }

    /// Write a pointer-sized value (a handle, an address, an interface
    /// pointer): all of it, so a 64-bit program's variable holds no stale
    /// upper half.
    fn write_ptr(&mut self, va: u32, value: u64) -> Option<()> {
        if self.ptr_size() == 8 {
            self.write_u64(va, value)
        } else {
            self.write_u32(va, value as u32)
        }
    }

    /// Read guest memory at a full 64-bit address (memory a 64-bit program
    /// has above 4 GiB).
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.read_bytes(u32::try_from(va).ok()?, len)
    }

    /// Read guest memory from a thread that has given the process's lock up
    /// (`kernel::lock::released`, `slow::rendering`): only memory that is
    /// there already, read without anything of the process's own (no page
    /// brought in, no reservation looked at), as the program's other
    /// threads read it meanwhile. None where it cannot be read so, and on
    /// runners that do not say they can: the caller reads it again with
    /// the lock.
    fn read_bytes_unlocked(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
        None
    }

    /// Write guest memory at a full 64-bit address.
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.write_bytes(u32::try_from(va).ok()?, bytes)
    }

    /// Write `len` copies of `value` at `va` (memset, a block zeroed) a
    /// piece at a time: a length a program got wrong, gigabytes, makes no
    /// buffer that size of OTW's (#348). As far as the memory goes, then
    /// None at the first piece that cannot be written.
    fn fill_bytes_at(&mut self, va: u64, value: u8, len: usize) -> Option<()> {
        let piece = vec![value; len.min(FILL_PIECE)];
        let mut done = 0;
        while done < len {
            let count = (len - done).min(FILL_PIECE);
            self.write_bytes_at(va.checked_add(done as u64)?, &piece[..count])?;
            done += count;
        }
        Some(())
    }

    /// `fill_bytes_at` below 4 GiB.
    fn fill_bytes(&mut self, va: u32, value: u8, len: usize) -> Option<()> {
        self.fill_bytes_at(u64::from(va), value, len)
    }

    /// Make `[va, va + len)` read as zeros, giving its whole pages back to
    /// the host (#2208: decommitted, discarded, reset memory); false where
    /// this memory cannot (nothing done then: the caller writes zeros).
    fn discard_at(&mut self, _va: u64, _len: usize) -> bool {
        false
    }

    /// Whether the page at `va` (whole) has memory behind it: one never
    /// touched, or not since `discard_at` gave it back, has none, and
    /// asking makes none (#2384). None where this memory does not know.
    fn page_made(&mut self, _va: u64) -> Option<bool> {
        None
    }

    /// Zero `[va, va + len)`: given back where the memory can, else
    /// written.
    fn zero_pages_at(&mut self, va: u64, len: usize) -> Option<()> {
        if self.discard_at(va, len) {
            return Some(());
        }
        self.fill_bytes_at(va, 0, len)
    }

    /// `[va, va + len)` is decommitted (MEM_DECOMMIT): as `discard_at`,
    /// and where the commit charge is counted (the bare-metal kernel,
    /// #2341) its pages are charged no longer, which a discard's stay.
    /// False where the memory cannot be given back (the charge is taken
    /// off all the same: the caller writes zeros).
    fn decommit_at(&mut self, va: u64, len: usize) -> bool {
        self.discard_at(va, len)
    }

    /// `decommit_at`, written with zeros where the memory cannot be
    /// given back.
    fn decommit_pages_at(&mut self, va: u64, len: usize) -> Option<()> {
        if self.decommit_at(va, len) {
            return Some(());
        }
        self.fill_bytes_at(va, 0, len)
    }

    /// The pages of `[va, va + len)` are committed: those not charged
    /// yet are charged (new pages below 4 GiB, and decommitted pages
    /// committed again anywhere; `map_shared` charges a new piece above
    /// 4 GiB itself). False when the machine's memory is committed
    /// already.
    fn commit_at(&mut self, _va: u64, _len: u64) -> bool {
        true
    }

    /// Map `size` bytes at exactly `va` if that range is free.
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        false
    }

    /// Unmap a range mapped with `map_region` or `map_exact`.
    fn unmap(&mut self, _va: u32, _size: u32) -> bool {
        false
    }

    /// Map `size` zeroed bytes at `va`, which may lie above 4 GiB (memory a
    /// 64-bit program reserves past what OTW's 32-bit addresses reach). With
    /// `alias`, the same bytes also replace the reserved low range there, so
    /// a pointer to them that reaches OTW cut to 32 bits still finds them.
    fn map_shared(&mut self, _va: u64, _size: u64, _alias: Option<u32>) -> bool {
        false
    }

    /// Unmap a range mapped with `map_shared` (and its alias, which is left
    /// unmapped).
    fn unmap_shared(&mut self, _va: u64) -> bool {
        false
    }

    /// Map `size` bytes of `memory` from `offset` (page-aligned) somewhere
    /// free from `preferred` up: a view of a section other processes may
    /// map too. Returns the address.
    fn map_section(&mut self, _memory: std::sync::Arc<SharedMemory>, _offset: usize, _size: u32, _preferred: u32) -> Option<u32> {
        None
    }

    /// Unmap a view mapped with `map_section`.
    fn unmap_section(&mut self, _va: u32) -> bool {
        false
    }

    /// Map `pages` copy-on-write at `va`, a range the caller has reserved
    /// (`map_region`): the process reads the pages other processes map
    /// too, and a page it (or the kernel for it) writes becomes its own
    /// copy. False when this runner cannot; the caller then writes the
    /// bytes in.
    fn map_shared_pages(&mut self, _va: u32, _pages: &std::sync::Arc<SharedPages>) -> bool {
        false
    }

    /// Whether `map_shared_pages` can map pages here (else making them is
    /// no use).
    fn can_share_pages(&self) -> bool {
        false
    }

    /// The thread runs on a host thread of its own, with a CPU of its own
    /// (it never comes off the CPU for others, and does not take the
    /// first thread's place: input scripts, the host's events).
    fn is_worker(&self) -> bool {
        false
    }

    /// Apply the address-space changes other CPUs made (a thread that
    /// waits keeps up with them, so unmapped ranges can be given out
    /// again).
    fn sync_memory(&mut self) {}

    /// Other threads of the process run on CPUs of their own (a wait can
    /// be ended by them).
    fn others_running(&self) -> bool {
        false
    }

    /// The protection of [va, va + size) changed (VirtualProtect, a new
    /// VirtualAlloc over freed memory, VirtualFree): a CPU back end that
    /// keeps data from running (DEP) forgets which of those pages it let
    /// code run in, and asks again (`SystemCalls::page_executable`); every
    /// CPU drops what it translated there. 64-bit addresses: a 64-bit
    /// program's memory above 4 GiB too (SpiderMonkey's JIT code, #522).
    fn protection_changed(&mut self, _va: u64, _size: u64) {}

    /// What the program may do with the whole pages of [va, va + size)
    /// (#1408: a view mapped read-only, or made read-only or no-access by
    /// VirtualProtect): its own accesses beyond that fault as Windows' do
    /// (an access violation with the write flag and the address). OTW's
    /// own reads and writes there (filling a view, writing it back) go on
    /// as before. Whether running code there is allowed stays DEP's
    /// (`protection_changed`). False where the back end keeps no rights
    /// per page (a test's memory, or one that does not).
    fn set_page_access(&mut self, _va: u64, _size: u64, _access: PageAccess) -> bool {
        false
    }

    /// Whether the CPU back end keeps this process's data from running
    /// (DEP); None for a view that does not know (no back end).
    fn keeps_data_from_running(&mut self) -> Option<bool> {
        None
    }

    /// Start or stop keeping data from running (SetProcessDEPPolicy).
    /// False where the back end cannot change it now.
    fn set_keep_data_from_running(&mut self, _on: bool) -> bool {
        false
    }

    /// Clean the data cache to PoU and invalidate the instruction cache
    /// over `[va, va + size)` (or all mapped executable/writable user pages
    /// when `va == 0` or `size == 0`) on targets with split I/D caches.
    fn flush_instruction_cache(&mut self, _va: u64, _size: u64) {}

    /// The mapped ranges, as (first, last) addresses inclusive.
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        Vec::new()
    }

    /// Add a static TLS template (a DLL loaded at run time with
    /// `__declspec(thread)` data): every thread gets a copy. Returns the
    /// module's TLS index.
    fn add_tls(&mut self, _template: &[u8]) -> Option<u32> {
        None
    }

    /// The module with TLS index `index` ([`add_tls`](Self::add_tls)) was
    /// unloaded: the index may be another's (`tls_templates`).
    fn remove_tls(&mut self, _index: u32) {}

    /// Whether the running guest process uses the ARM64 (`0xAA64`) ABI.
    fn is_arm64(&self) -> bool {
        false
    }

    /// The low 64 bits of XMM register `index` on x64, or NEON `Q0..Q7`
    /// (`S0..S7` / `D0..D7`) on ARM64.
    fn xmm(&mut self, _index: usize) -> u64 {
        0
    }

    /// Set the low 64 bits of XMM0 (an x64 floating-point result).
    fn set_xmm0(&mut self, _bits: u64) {}

    /// Call guest code `func` as `stdcall(args...)` and return its EAX. Only
    /// a running CPU backend can do this; other views return `None`.
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        self.call_guest_ex(func, args, None, None)
    }

    /// Call guest code with full 64-bit arguments, returning all of RAX (EAX
    /// in a 32-bit process). Only for code known to be below 4 GiB (OTW's
    /// own stubs, a DLL OTW placed): a function the program hands over
    /// goes through [`call_guest_at`](Self::call_guest_at), which keeps a
    /// 64-bit program's address whole (#271).
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let narrow: Vec<u32> = args.iter().map(|&value| value as u32).collect();
        self.call_guest(func, &narrow).map(u64::from)
    }

    /// [`call_guest_wide`](Self::call_guest_wide) of code at a full 64-bit
    /// address (a 64-bit program's function above 4 GiB, such as a C
    /// runtime comparison function). Runners that cannot run code up there
    /// call nothing for such an address.
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_wide(u32::try_from(func).ok()?, args)
    }

    /// [`call_guest_at`](Self::call_guest_at) of a function that takes
    /// `float`/`double` arguments by value or returns one: `floats[i]`
    /// marks `args[i]` as one (its bits; a `float`'s in the low 32). The
    /// convention puts them in vector registers: x64, XMM0-XMM3 by
    /// position (the integer register of that position holds the same
    /// bits, as for a call to a varargs function; the fifth on, on the
    /// stack like any value); ARM64, V0-V7 in their order, apart from the
    /// integer ones. A 32-bit call has them on the stack as any value.
    /// Returns RAX (X0, EAX) and the low 64 bits of XMM0 (V0), where a
    /// floating-point result is; for a 32-bit call, ST0 (where its
    /// `float` or `double` result is) rounded to a double's bits
    /// ([`f80_to_f64`]), the x87 stack left as it was before. Views that
    /// cannot set those registers call nothing when a float is marked.
    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        if floats.iter().any(|&float| float) {
            return None;
        }
        self.call_guest_at(func, args).map(|value| (value, 0))
    }

    /// Like [`GuestMemory::call_guest`], optionally setting EBP (exception
    /// funclets address their frame through it) and ECX (`thiscall`).
    fn call_guest_ex(
        &mut self,
        _func: u32,
        _args: &[u32],
        _ebp: Option<u32>,
        _ecx: Option<u32>,
    ) -> Option<u32> {
        None
    }

    /// Map `size` bytes of zeroed memory at `preferred` when that range is
    /// free, otherwise at the lowest free 64 KiB-aligned range above it.
    /// Returns the address, or `None` without a running CPU or space.
    fn map_region(&mut self, _preferred: u32, _size: u32) -> Option<u32> {
        None
    }

    /// Create a thread of this process that will run `entry(param)` on a
    /// stack of its own. Returns its ID; it runs once given the CPU.
    fn create_thread(&mut self, _entry: u32, _param: u32, _stack_size: u32) -> Option<u32> {
        None
    }

    /// The running thread (1 is the process's first thread).
    fn current_thread(&self) -> u32 {
        1
    }

    /// The running thread's TIB (FS:0).
    fn current_tib(&self) -> u32 {
        crate::layout::TIB_BASE
    }

    /// Threads that are not on the CPU and have not ended.
    fn waiting_threads(&self) -> Vec<u32> {
        Vec::new()
    }

    /// The threads that gave the running one the CPU from inside one of
    /// their calls, outermost first (on the headless runner the first
    /// thread, which runs the others): each goes on once the thread it
    /// ran waits or ends. Not among `waiting_threads`, yet one of them
    /// may still set what the running thread waits for (#274).
    fn threads_beneath(&self) -> Vec<u32> {
        Vec::new()
    }

    /// Give a waiting thread the CPU until it waits again or ends.
    fn run_thread(&mut self, _id: u32) -> Option<ThreadRun> {
        None
    }

    /// Take the running thread off the CPU when this call returns; the call
    /// is made again when the thread next runs. False when the thread cannot
    /// stop here: it is the first thread, or inside a callback.
    fn suspend_thread(&mut self) -> bool {
        false
    }

    /// Give the CPU up where the running thread is, in the middle of this
    /// call, until it is next given the CPU (`run_thread`): the call then
    /// goes on from here (true). For a thread that cannot come off the
    /// CPU by making its call again (`suspend_thread`: it is inside a
    /// callback) but has a host stack of its own to wait on (#489). The
    /// caller records what the thread waits for first, as for
    /// `suspend_thread`: the thread counts among `waiting_threads` until
    /// it is run again. False: it stays on the CPU (the first thread; a
    /// thread on a CPU of its own; a process that is ending; bare metal,
    /// where a thread that waits blocks in the kernel).
    fn park_thread(&mut self) -> bool {
        false
    }

    /// End the running thread (not the first one) when this call returns.
    fn end_thread(&mut self, _code: u32) -> bool {
        false
    }

    /// The process ends with `code` in the middle of the running thread's
    /// call: another process ended it (TerminateProcess, #770), or the
    /// thread asks, as it ends the process, for a lock one that is gone
    /// held (#2620). The call gives way (`stopping`), no program code of
    /// it runs again, and its runner unwinds. False where the runner ends
    /// a process ended by another itself (the bare-metal kernel) or
    /// cannot.
    fn end_process(&mut self, _code: u32) -> bool {
        false
    }

    /// TerminateThread on thread `id` of this process, not the running
    /// one (#582): ended at once if it is off the CPU waiting to be run
    /// again (its registers and its place in the process go; returns
    /// true, and the caller ends it as threads end: its handle signalled,
    /// its mutexes abandoned). Otherwise false: it runs on a CPU of its
    /// own or is under the running thread on the host stack, and ends
    /// where its runner next looks (`terminate::code_of`); a thread on a
    /// CPU of its own is taken back from program code meanwhile. Or it
    /// is off the CPU in the middle of a call (`park_thread`): it is to
    /// be run once more, and ends as its call returns.
    fn terminate_thread(&mut self, _id: u32) -> bool {
        false
    }

    /// Register values at the current API call (ESP points at the return
    /// address).
    fn registers(&mut self) -> Option<Registers> {
        None
    }

    /// Thread `id` of this process, not the running one, as it is off the
    /// CPU (#508: GetThreadContext, a crash dump's other threads): its
    /// registers where it goes on. A thread in a call into the system (a
    /// wait) is given where that call returns ([`at_call_return`]). None
    /// for the running thread (`full_registers`), a thread running its
    /// own code on a CPU of its own, and runners that cannot tell.
    fn thread_registers(&mut self, _id: u32) -> Option<FullRegisters> {
        None
    }

    /// Thread `id`'s TEB (a 32-bit process's TIB), any thread of the
    /// process that has not ended.
    fn thread_teb(&self, _id: u32) -> Option<u64> {
        None
    }

    /// SuspendThread or GetThreadContext on thread `id` of this process,
    /// not the running one (#642): one running its own code on a CPU of
    /// its own is brought back to the kernel, where it looks whether it is
    /// to stop (`suspend`), as TerminateThread's kick does (#582).
    fn kick_thread(&mut self, _id: u32) {}

    /// The running thread, asked to stop (`suspend`) while it waits in a
    /// call (#642): its registers where the call returns are left in
    /// `suspend` for GetThreadContext (runners whose other threads' calls
    /// `thread_registers` cannot see).
    fn park_in_call(&mut self) {}

    /// Ask the CPU backend to continue at `resume` instead of returning from
    /// the current API call, unwinding nested callbacks as needed.
    fn request_resume(&mut self, _resume: Resume) {}

    /// Resume with every register of a 64-bit thread set.
    fn request_resume_full(&mut self, _registers: FullRegisters) {}

    /// Set the running thread's general and XMM registers (not RIP).
    fn set_full_registers(&mut self, _registers: &FullRegisters) {}

    /// The running thread's registers (64-bit processes).
    fn full_registers(&mut self) -> Option<FullRegisters> {
        None
    }

    /// The stack pointers at which the subsystem called into guest code
    /// (outermost first): where each callback's caller continues. Whole:
    /// a 64-bit program's stack may be above 4 GiB (#2059).
    fn callback_levels(&self) -> Vec<u64> {
        Vec::new()
    }

    fn resume_pending(&self) -> bool {
        false
    }

    /// Whether exception handlers run in guest code: the call that raised
    /// returns into each handler, which returns into the next step of the
    /// dispatch (`seh64`), rather than as callbacks nested in that call.
    /// A handler can then come off the CPU when it waits (#478).
    fn handlers_in_guest(&self) -> bool {
        false
    }

    /// Guest address of the user-mode exception dispatcher, where raised
    /// exceptions continue.
    fn exception_dispatcher(&self) -> Option<u32> {
        None
    }

    /// Whether the program may give the CPU to other programs now: it runs
    /// on a shared desktop and is at its top level (not inside a callback).
    fn can_yield(&self) -> bool {
        false
    }

    /// Give the CPU to other programs: the current API call is abandoned and
    /// made again when the program next runs. Returns false if not allowed.
    fn yield_now(&mut self) -> bool {
        false
    }

    /// Let the host window system deliver pending input. `block` allows a
    /// short wait when the guest has nothing else to do.
    fn pump(&mut self, _block: bool) {}

    /// Whether a host window system is attached.
    fn has_host(&self) -> bool {
        false
    }

    /// Whether a thread waiting for messages sleeps until one comes (it is
    /// woken: `kobj::KEY_MESSAGES`), rather than calling `pump(true)` and
    /// looking again: where pumping only sleeps (the bare-metal kernel,
    /// whose desktop runs on its own), each look took the process's lock
    /// back, a thousand times a second (#176).
    fn parks_for_messages(&self) -> bool {
        false
    }

    /// Whether the process is exiting (or faulted) inside a callback.
    fn stopping(&self) -> bool {
        false
    }

    /// How many times this thread's memory was read or written above
    /// 4 GiB (`read_bytes_at`, `write_bytes_at`) so far, on a memory that
    /// counts them (the emulator's); None on one that does not. What
    /// OTW_TRACE_HIGH tells a call that took a 64-bit program's pointer
    /// cut to 32 bits by (#2375).
    fn high_accesses(&self) -> Option<u64> {
        None
    }
}

/// The accesses above 4 GiB of the host thread's guest memory
/// (`GuestMemory::high_accesses`).
#[cfg(feature = "emulator")]
pub(crate) mod high_access {
    #[allow(unused_imports)]
    use crate::platform as std;
    use core::cell::Cell;

    thread_local! {
        static COUNT: Cell<u64> = const { Cell::new(0) };
    }

    /// An access at `va`, counted if it is above 4 GiB.
    pub(crate) fn note(va: u64) {
        if va > u64::from(u32::MAX) {
            COUNT.with(|count| count.set(count.get().wrapping_add(1)));
        }
    }

    pub(crate) fn count() -> u64 {
        COUNT.with(Cell::get)
    }
}

/// Any guest memory as a `dyn GuestMemory`: what a function generic over
/// `M: GuestMemory + ?Sized` hands to code that takes the trait object
/// (the DLL registry's leaves, `win32::dlls::registry`). An unsized `M`
/// (itself a `dyn GuestMemory`) cannot be coerced; this borrows it on the
/// stack instead, with no allocation. Every method is passed on, so the
/// memory behind it answers as itself (a method added to the trait must be
/// added here too: `as_dyn_passes_every_method_on` checks the count).
pub struct AsDyn<'m, M: GuestMemory + ?Sized>(pub &'m mut M);

impl<M: GuestMemory + ?Sized> GuestMemory for AsDyn<'_, M> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn read_u32(&mut self, va: u32) -> Option<u32> {
        self.0.read_u32(va)
    }
    fn read_u64(&mut self, va: u32) -> Option<u64> {
        self.0.read_u64(va)
    }
    fn write_u64(&mut self, va: u32, value: u64) -> Option<()> {
        self.0.write_u64(va, value)
    }
    fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
        self.0.compare_exchange_u32(va, current, new)
    }
    fn update_u32(&mut self, va: u32, change: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
        self.0.update_u32(va, change)
    }
    fn compare_exchange_u32_at(&mut self, va: u64, current: u32, new: u32) -> Option<Result<u32, u32>> {
        self.0.compare_exchange_u32_at(va, current, new)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn read_ptr(&mut self, va: u32) -> Option<u64> {
        self.0.read_ptr(va)
    }
    fn write_ptr(&mut self, va: u32, value: u64) -> Option<()> {
        self.0.write_ptr(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes_at(va, len)
    }
    fn read_bytes_unlocked(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes_unlocked(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes_at(va, bytes)
    }
    fn fill_bytes_at(&mut self, va: u64, value: u8, len: usize) -> Option<()> {
        self.0.fill_bytes_at(va, value, len)
    }
    fn fill_bytes(&mut self, va: u32, value: u8, len: usize) -> Option<()> {
        self.0.fill_bytes(va, value, len)
    }
    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        self.0.discard_at(va, len)
    }
    fn page_made(&mut self, va: u64) -> Option<bool> {
        self.0.page_made(va)
    }
    fn zero_pages_at(&mut self, va: u64, len: usize) -> Option<()> {
        self.0.zero_pages_at(va, len)
    }
    fn decommit_at(&mut self, va: u64, len: usize) -> bool {
        self.0.decommit_at(va, len)
    }
    fn decommit_pages_at(&mut self, va: u64, len: usize) -> Option<()> {
        self.0.decommit_pages_at(va, len)
    }
    fn commit_at(&mut self, va: u64, len: u64) -> bool {
        self.0.commit_at(va, len)
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        self.0.map_exact(va, size)
    }
    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.0.unmap(va, size)
    }
    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        self.0.map_shared(va, size, alias)
    }
    fn unmap_shared(&mut self, va: u64) -> bool {
        self.0.unmap_shared(va)
    }
    fn map_section(&mut self, memory: std::sync::Arc<SharedMemory>, offset: usize, size: u32, preferred: u32) -> Option<u32> {
        self.0.map_section(memory, offset, size, preferred)
    }
    fn unmap_section(&mut self, va: u32) -> bool {
        self.0.unmap_section(va)
    }
    fn map_shared_pages(&mut self, va: u32, pages: &std::sync::Arc<SharedPages>) -> bool {
        self.0.map_shared_pages(va, pages)
    }
    fn can_share_pages(&self) -> bool {
        self.0.can_share_pages()
    }
    fn is_worker(&self) -> bool {
        self.0.is_worker()
    }
    fn sync_memory(&mut self) {
        self.0.sync_memory()
    }
    fn others_running(&self) -> bool {
        self.0.others_running()
    }
    fn protection_changed(&mut self, va: u64, size: u64) {
        self.0.protection_changed(va, size)
    }
    fn set_page_access(&mut self, va: u64, size: u64, access: PageAccess) -> bool {
        self.0.set_page_access(va, size, access)
    }
    fn keeps_data_from_running(&mut self) -> Option<bool> {
        self.0.keeps_data_from_running()
    }
    fn set_keep_data_from_running(&mut self, on: bool) -> bool {
        self.0.set_keep_data_from_running(on)
    }
    fn flush_instruction_cache(&mut self, va: u64, size: u64) {
        self.0.flush_instruction_cache(va, size)
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        self.0.mapped()
    }
    fn add_tls(&mut self, template: &[u8]) -> Option<u32> {
        self.0.add_tls(template)
    }
    fn remove_tls(&mut self, index: u32) {
        self.0.remove_tls(index)
    }
    fn is_arm64(&self) -> bool {
        self.0.is_arm64()
    }
    fn xmm(&mut self, index: usize) -> u64 {
        self.0.xmm(index)
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.0.set_xmm0(bits)
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        self.0.call_guest(func, args)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.0.call_guest_wide(func, args)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.0.call_guest_at(func, args)
    }
    fn call_guest_float(&mut self, func: u64, args: &[u64], floats: &[bool]) -> Option<(u64, u64)> {
        self.0.call_guest_float(func, args, floats)
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, ecx: Option<u32>) -> Option<u32> {
        self.0.call_guest_ex(func, args, ebp, ecx)
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        self.0.map_region(preferred, size)
    }
    fn create_thread(&mut self, entry: u32, param: u32, stack_size: u32) -> Option<u32> {
        self.0.create_thread(entry, param, stack_size)
    }
    fn current_thread(&self) -> u32 {
        self.0.current_thread()
    }
    fn current_tib(&self) -> u32 {
        self.0.current_tib()
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.0.waiting_threads()
    }
    fn threads_beneath(&self) -> Vec<u32> {
        self.0.threads_beneath()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.0.run_thread(id)
    }
    fn suspend_thread(&mut self) -> bool {
        self.0.suspend_thread()
    }
    fn park_thread(&mut self) -> bool {
        self.0.park_thread()
    }
    fn end_thread(&mut self, code: u32) -> bool {
        self.0.end_thread(code)
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.0.end_process(code)
    }

    fn terminate_thread(&mut self, id: u32) -> bool {
        self.0.terminate_thread(id)
    }
    fn registers(&mut self) -> Option<Registers> {
        self.0.registers()
    }
    fn thread_registers(&mut self, id: u32) -> Option<FullRegisters> {
        self.0.thread_registers(id)
    }
    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.0.thread_teb(id)
    }
    fn kick_thread(&mut self, id: u32) {
        self.0.kick_thread(id)
    }
    fn park_in_call(&mut self) {
        self.0.park_in_call()
    }
    fn request_resume(&mut self, resume: Resume) {
        self.0.request_resume(resume)
    }
    fn request_resume_full(&mut self, registers: FullRegisters) {
        self.0.request_resume_full(registers)
    }
    fn set_full_registers(&mut self, registers: &FullRegisters) {
        self.0.set_full_registers(registers)
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        self.0.full_registers()
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.0.callback_levels()
    }
    fn resume_pending(&self) -> bool {
        self.0.resume_pending()
    }
    fn handlers_in_guest(&self) -> bool {
        self.0.handlers_in_guest()
    }
    fn exception_dispatcher(&self) -> Option<u32> {
        self.0.exception_dispatcher()
    }
    fn can_yield(&self) -> bool {
        self.0.can_yield()
    }
    fn yield_now(&mut self) -> bool {
        self.0.yield_now()
    }
    fn pump(&mut self, block: bool) {
        self.0.pump(block)
    }
    fn has_host(&self) -> bool {
        self.0.has_host()
    }
    fn parks_for_messages(&self) -> bool {
        self.0.parks_for_messages()
    }
    fn stopping(&self) -> bool {
        self.0.stopping()
    }
    fn high_accesses(&self) -> Option<u64> {
        self.0.high_accesses()
    }
}

/// General registers as seen by an API thunk.
#[derive(Clone, Copy, Debug, Default)]
pub struct Registers {
    pub eax: u32,
    pub ebx: u32,
    pub ecx: u32,
    pub edx: u32,
    pub esi: u32,
    pub edi: u32,
    pub ebp: u32,
    pub esp: u32,
}

/// Every register of a 64-bit thread that exception handling saves and
/// restores (CONTEXT order: RAX, RCX, RDX, RBX, RSP, RBP, RSI, RDI, R8-R15).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FullRegisters {
    pub gpr: [u64; 16],
    pub rip: u64,
    pub eflags: u64,
    pub mxcsr: u32,
    pub xmm: [[u8; 16]; 16],
    pub arm64_x: [u64; 31],
    pub arm64_sp: u64,
    pub arm64_pc: u64,
    pub cpsr: u32,
    pub fpcr: u32,
    pub fpsr: u32,
    pub v: [[u8; 16]; 32],
    /// The x87 state as the first 160 bytes of an FXSAVE image in its
    /// 32-bit form (FCW, FSW, abridged tags, FOP, FIP, FCS, FDP, FDS; ST0-ST7
    /// in 16-byte slots; MXCSR's bytes unused: `mxcsr` holds it), where a
    /// runner has it; all zero where it has not (#1106). A runner given
    /// registers with it all zero leaves the thread's x87 as it is.
    pub x87: [[u8; 16]; 10],
    /// Dr0-Dr3, Dr6 and Dr7 as GetThreadContext reads them and
    /// SetThreadContext gives them (`debugregs` keeps them by thread; the
    /// runners neither read nor apply these, #1106).
    pub dr: [u64; 6],
}

impl FullRegisters {
    /// The x87 image as bytes (zeros: not known).
    pub fn x87_image(&self) -> [u8; 160] {
        let mut bytes = [0u8; 160];
        for (row, chunk) in self.x87.iter().zip(bytes.chunks_mut(16)) {
            chunk.copy_from_slice(row);
        }
        bytes
    }

    /// Sets the x87 image from bytes.
    pub fn set_x87_image(&mut self, bytes: &[u8; 160]) {
        for (row, chunk) in self.x87.iter_mut().zip(bytes.chunks(16)) {
            row.copy_from_slice(chunk);
        }
    }

    /// Whether a runner gave (or a context set) the x87 state.
    pub fn has_x87(&self) -> bool {
        self.x87.iter().any(|row| row.iter().any(|&b| b != 0))
    }
}

/// The registers of a thread stopped in a call into the system (at the
/// call's thunk, the return address just pushed: x86's stack, ARM64's
/// link register) as they are once the call returns: at the return
/// address, the stack pointer past it (#508). As on Windows, where a
/// waiting thread's frames start in the system's code and go on in the
/// program's, a stack walk then starts in the function that made the
/// call. `read` reads a pointer-sized value; `x64`: 8-byte pointers.
/// Unchanged when the return address cannot be read.
pub fn at_call_return(full: &mut FullRegisters, x64: bool, arm64: bool, read: &mut dyn FnMut(u64) -> Option<u64>) {
    if arm64 {
        full.arm64_pc = full.arm64_x[30];
        return;
    }
    let sp = full.gpr[4];
    if let Some(back) = read(sp) {
        full.rip = back;
        full.gpr[4] = sp + if x64 { 8 } else { 4 };
    }
}

/// A non-local transfer of control requested by exception handling.
/// `regs` restores eax, ebx, ecx, edx, esi, edi when present; `eflags`
/// the flags a 32-bit program may set ([`USER_EFLAGS_32`], the others as
/// they are) when present: NtContinue of a CONTEXT_CONTROL context, a
/// handler's EXCEPTION_CONTINUE_EXECUTION (#1562).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resume {
    pub eip: u32,
    pub esp: u32,
    pub ebp: u32,
    pub regs: Option<[u32; 6]>,
    pub eflags: Option<u32>,
}

/// EFlags a 32-bit (WOW64) thread's context sets on Windows: CF, PF, AF,
/// ZF, SF, TF, DF, OF, NT, AC and ID; not IOPL, RF, VM, VIF, VIP, and IF
/// stays set (`rtl1445.c` round 3, Server 2025, #1562).
pub const USER_EFLAGS_32: u32 = 0x0024_4DD5;

/// The same for an x64 thread: CF, PF, AF, ZF, SF, TF, DF, OF and ID; not
/// NT or AC either (`rtl1445.c` round 3, x64, #1562).
pub const USER_EFLAGS_64: u32 = 0x0020_0DD5;

/// The trap flag: one instruction runs, then EXCEPTION_SINGLE_STEP.
pub const EFLAGS_TF: u32 = 0x100;

/// The direction flag: the string instructions go down in memory.
pub const EFLAGS_DF: u32 = 0x400;

/// `current` with a context's `eflags` for the bits of `mask`
/// ([`USER_EFLAGS_32`], [`USER_EFLAGS_64`]); IF and the rest as they are.
pub fn merge_eflags(current: u32, eflags: u32, mask: u32) -> u32 {
    (current & !mask) | (eflags & mask)
}

/// Result of one emulated API call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApiOutcome {
    /// Value returned to the guest in EAX.
    pub value: u32,
    /// The full 64-bit result (RAX) when the function produced one; a
    /// 64-bit caller otherwise gets `value` widened (see
    /// [`crate::syscall::widen`]).
    pub wide: Option<u64>,
    /// Number of `stdcall` bytes-worth of arguments the backend must pop.
    pub arg_count: usize,
    /// Set when the guest asked the VM to terminate.
    pub exit_code: Option<u32>,
}

impl ApiOutcome {
    pub const fn new(value: u32, arg_count: usize) -> Self {
        Self {
            value,
            wide: None,
            arg_count,
            exit_code: None,
        }
    }

    /// A result with all 64 bits given (for a 32-bit caller, the low half).
    pub const fn wide(value: u64, arg_count: usize) -> Self {
        Self {
            value: value as u32,
            wide: Some(value),
            arg_count,
            exit_code: None,
        }
    }

    /// A signed result: -1 is all ones in RAX too.
    pub const fn signed(value: i32, arg_count: usize) -> Self {
        Self::wide(value as i64 as u64, arg_count)
    }

    /// Result of a `cdecl` call: arguments are popped by the guest caller.
    pub const fn cdecl(value: u32) -> Self {
        Self::new(value, 0)
    }
}

/// Read a NUL-terminated byte string (at most 4 KiB).
pub fn read_cstr(memory: &mut dyn GuestMemory, va: u32) -> Vec<u8> {
    if va == 0 {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut offset = 0u32;
    while offset < 4096 {
        let Some(bytes) = memory.read_bytes(va.wrapping_add(offset), 32) else {
            break;
        };
        for byte in bytes {
            if byte == 0 {
                return result;
            }
            result.push(byte);
        }
        offset = offset.wrapping_add(32);
    }
    result
}

/// A NUL-terminated string of any length (`lstrlenA` and the like read
/// whole documents: Notepad checks a file it loaded has no NUL in it), up to
/// the first unreadable byte.
pub fn read_long_cstr(memory: &mut dyn GuestMemory, va: u32) -> Vec<u8> {
    const LIMIT: u32 = 1 << 28;
    let mut result = Vec::new();
    if va == 0 {
        return result;
    }
    let mut offset = 0u32;
    while offset < LIMIT {
        let at = va.wrapping_add(offset);
        // To the end of the page, so an unmapped page after the string's
        // own is never read.
        let chunk = 0x1000 - (at & 0xFFF);
        let Some(bytes) = memory.read_bytes(at, chunk as usize) else {
            break;
        };
        match bytes.iter().position(|&b| b == 0) {
            Some(end) => {
                result.extend_from_slice(&bytes[..end]);
                return result;
            }
            None => result.extend_from_slice(&bytes),
        }
        offset = offset.wrapping_add(chunk);
    }
    result
}

pub fn write_cstr(memory: &mut dyn GuestMemory, va: u32, bytes: &[u8]) -> Option<()> {
    if va == 0 {
        return Some(());
    }
    let mut buffer = Vec::with_capacity(bytes.len() + 1);
    buffer.extend_from_slice(bytes);
    buffer.push(0);
    memory.write_bytes(va, &buffer)
}

/// Reads and writes at a full 64-bit address (#1919): a pointer a 64-bit
/// program hands over, whole. Its memory may lie above 4 GiB with no low
/// mirror (the MSYS2 runtime's heap at 0x8_0000_0000, its thread stacks at
/// 0x6_0000_0000: their low halves are 0), so a handler that cuts such a
/// pointer to 32 bits reads or writes some other memory. Below 4 GiB each
/// is the trait's own access, as before.
pub trait GuestMemoryAt: GuestMemory {
    fn read_u16_at(&mut self, va: u64) -> Option<u16> {
        let bytes = self.read_bytes_at(va, 2)?;
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn read_u32_at(&mut self, va: u64) -> Option<u32> {
        match u32::try_from(va) {
            Ok(low) => self.read_u32(low),
            Err(_) => Some(u32::from_le_bytes(self.read_bytes_at(va, 4)?.try_into().ok()?)),
        }
    }

    fn write_u32_at(&mut self, va: u64, value: u32) -> Option<()> {
        match u32::try_from(va) {
            Ok(low) => self.write_u32(low, value),
            Err(_) => self.write_bytes_at(va, &value.to_le_bytes()),
        }
    }

    /// `update_u32` at a full 64-bit address (#1982), through
    /// `compare_exchange_u32_at`: returns the old value.
    fn update_u32_at(&mut self, va: u64, change: &mut dyn FnMut(u32) -> u32) -> Option<u32> {
        if let Ok(low) = u32::try_from(va) {
            return self.update_u32(low, change);
        }
        let mut current = self.read_u32_at(va)?;
        loop {
            match self.compare_exchange_u32_at(va, current, change(current))? {
                Ok(old) => return Some(old),
                Err(found) => current = found,
            }
        }
    }

    fn read_u64_at(&mut self, va: u64) -> Option<u64> {
        match u32::try_from(va) {
            Ok(low) => self.read_u64(low),
            Err(_) => Some(u64::from_le_bytes(self.read_bytes_at(va, 8)?.try_into().ok()?)),
        }
    }

    fn write_u64_at(&mut self, va: u64, value: u64) -> Option<()> {
        match u32::try_from(va) {
            Ok(low) => self.write_u64(low, value),
            Err(_) => self.write_bytes_at(va, &value.to_le_bytes()),
        }
    }

    /// A pointer-sized value (`read_ptr`) at a whole address.
    fn read_ptr_at(&mut self, va: u64) -> Option<u64> {
        if self.ptr_size() == 8 {
            self.read_u64_at(va)
        } else {
            self.read_u32_at(va).map(u64::from)
        }
    }

    /// A pointer-sized value (`write_ptr`) at a whole address.
    fn write_ptr_at(&mut self, va: u64, value: u64) -> Option<()> {
        if self.ptr_size() == 8 {
            self.write_u64_at(va, value)
        } else {
            self.write_u32_at(va, value as u32)
        }
    }
}

impl<M: GuestMemory + ?Sized> GuestMemoryAt for M {}

/// `read_cstr` at a whole address (#1919).
pub fn read_cstr_at(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    if let Ok(low) = u32::try_from(va) {
        return read_cstr(memory, low);
    }
    let mut result = Vec::new();
    let mut offset = 0u64;
    while offset < 4096 {
        // (Each piece within its page: a string ending just before an
        // unmapped page is read whole.)
        let at = va.wrapping_add(offset);
        let piece = (0x1000 - (at & 0xFFF)).min(32);
        let Some(bytes) = memory.read_bytes_at(at, piece as usize) else {
            break;
        };
        for byte in bytes {
            if byte == 0 {
                return result;
            }
            result.push(byte);
        }
        offset += piece;
    }
    result
}

/// `read_long_cstr` at a whole address (#1919).
pub fn read_long_cstr_at(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    if let Ok(low) = u32::try_from(va) {
        return read_long_cstr(memory, low);
    }
    const LIMIT: u64 = 1 << 28;
    let mut result = Vec::new();
    let mut offset = 0u64;
    while offset < LIMIT {
        let at = va.wrapping_add(offset);
        let chunk = 0x1000 - (at & 0xFFF);
        let Some(bytes) = memory.read_bytes_at(at, chunk as usize) else {
            break;
        };
        match bytes.iter().position(|&b| b == 0) {
            Some(end) => {
                result.extend_from_slice(&bytes[..end]);
                return result;
            }
            None => result.extend_from_slice(&bytes),
        }
        offset += chunk;
    }
    result
}

/// `write_cstr` at a whole address (#1919).
pub fn write_cstr_at(memory: &mut dyn GuestMemory, va: u64, bytes: &[u8]) -> Option<()> {
    if let Ok(low) = u32::try_from(va) {
        return write_cstr(memory, low, bytes);
    }
    let mut buffer = Vec::with_capacity(bytes.len() + 1);
    buffer.extend_from_slice(bytes);
    buffer.push(0);
    memory.write_bytes_at(va, &buffer)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A memory whose answers differ from the trait's defaults.
    struct Own;

    impl GuestMemory for Own {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![7; len])
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            None
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            None
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn is_arm64(&self) -> bool {
            true
        }
        fn xmm(&mut self, index: usize) -> u64 {
            index as u64 + 40
        }
        fn current_thread(&self) -> u32 {
            33
        }
        fn current_tib(&self) -> u32 {
            0x7FFD_E000
        }
    }

    fn through_dyn(memory: &mut dyn GuestMemory) -> (u32, bool, u64, u32, u32, Option<u32>) {
        (memory.ptr_size(), memory.is_arm64(), memory.xmm(2), memory.current_thread(), memory.current_tib(), memory.read_u32(0))
    }

    fn generic<M: GuestMemory + ?Sized>(memory: &mut M) -> (u32, bool, u64, u32, u32, Option<u32>) {
        through_dyn(&mut AsDyn(memory))
    }

    #[test]
    fn as_dyn_answers_as_the_memory_behind_it() {
        // A registry leaf (#401) given a generic caller's memory sees the
        // thread, the ABI and the registers of that memory, not defaults.
        let expected = (8, true, 42, 33, 0x7FFD_E000, Some(0x0707_0707));
        assert_eq!(generic(&mut Own), expected);
        let unsized_: &mut dyn GuestMemory = &mut Own;
        assert_eq!(generic(unsized_), expected);
    }

    #[test]
    fn arm64_puts_floating_point_arguments_apart_from_integer_ones() {
        // IVLCInput::put_rate(this, double) and a (this, double, long,
        // float) method: the doubles and floats in V0, V1 in their order,
        // the others in X0, X1 (#610). x64 instead counts them by position.
        let args = [0x1000, 2.5f64.to_bits(), 7, u64::from(1.5f32.to_bits())];
        let (integers, vectors) = split_arm64_args(&args, &[false, true, false, true]);
        assert_eq!(integers, vec![0x1000, 7]);
        assert_eq!(vectors, vec![2.5f64.to_bits(), u64::from(1.5f32.to_bits())]);
        assert_eq!(split_arm64_args(&[1, 2], &[]), (vec![1, 2], Vec::new()));
    }

    /// The 80-bit form of `value` (exact for any double).
    fn f80(value: f64) -> [u8; 10] {
        let bits = value.to_bits();
        let sign = (bits >> 63) as u16;
        let exponent = ((bits >> 52) & 0x7FF) as i32;
        let fraction = bits & 0x000F_FFFF_FFFF_FFFF;
        let (top, mantissa) = match exponent {
            0 if fraction == 0 => (0, 0),
            0 => {
                let shift = fraction.leading_zeros() - 11;
                ((-1022 - shift as i32 + 16383) as u16, (fraction << shift) << 11)
            }
            0x7FF => (0x7FFF, 1 << 63 | fraction << 11),
            _ => ((exponent - 1023 + 16383) as u16, 1 << 63 | fraction << 11),
        };
        let mut bytes = [0u8; 10];
        bytes[..8].copy_from_slice(&mantissa.to_le_bytes());
        bytes[8..].copy_from_slice(&(sign << 15 | top).to_le_bytes());
        bytes
    }

    #[test]
    fn st0_reads_back_as_the_nearest_double() {
        // #623: a 32-bit method's float or double result, on the x87
        // stack. Doubles and floats come back exactly, signs and zeros,
        // infinities and NaNs as they are, subnormals too.
        for value in [2.5, -2.5, 8.0, 0.1, 1.0 / 3.0, f64::from(0.1f32), f64::MAX, f64::MIN_POSITIVE, 5e-324, 1.5e-310, 0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(f80_to_f64(f80(value)).to_bits(), value.to_bits(), "{value:e}");
        }
        assert!(f80_to_f64(f80(f64::NAN)).is_nan());
        // 1/3 in full 64-bit precision (0xAAAA...AB): rounded to the
        // nearest double, as FSTP QWORD gives it.
        let third = [0xAB, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xFD, 0x3F];
        assert_eq!(f80_to_f64(third), 1.0 / 3.0);
        // Halfway between two doubles: to the even one. 1 + 2^-53 -> 1;
        // 1 + 3 * 2^-53 -> 1 + 2^-51.
        let one = |low: u64| {
            let mut b = [0u8; 10];
            b[..8].copy_from_slice(&(1u64 << 63 | low).to_le_bytes());
            b[8..].copy_from_slice(&0x3FFFu16.to_le_bytes());
            b
        };
        assert_eq!(f80_to_f64(one(1 << 10)), 1.0);
        assert_eq!(f80_to_f64(one(3 << 10)), 1.0 + f64::EPSILON * 2.0);
        // Beyond a double's range: infinity; below it: zero.
        assert_eq!(f80_to_f64([0, 0, 0, 0, 0, 0, 0, 0x80, 0xFF, 0x43]), f64::INFINITY);
        assert_eq!(f80_to_f64([0, 0, 0, 0, 0, 0, 0, 0x80, 0x00, 0x80]).to_bits(), (-0.0f64).to_bits());
    }

    #[test]
    fn a_view_without_a_cpu_calls_nothing_with_a_float_in_a_register() {
        // (No CPU to set XMM0 on: the call is not made, rather than made
        // with the argument missing.)
        assert_eq!(Own.call_guest_float(0x1000, &[1, 2], &[false, true]), None);
        assert_eq!(Own.call_guest_float(0x1000, &[1, 2], &[false, false]), None, "and without a float, call_guest_at's answer");
    }

    #[test]
    fn a_thread_in_a_call_is_shown_where_the_call_returns() {
        // x64: the return address on the stack, popped.
        let mut full = FullRegisters { rip: 0x7000_0010, ..FullRegisters::default() };
        full.gpr[4] = 0x8_0F00;
        at_call_return(&mut full, true, false, &mut |at| (at == 0x8_0F00).then_some(0x40_1234));
        assert_eq!((full.rip, full.gpr[4]), (0x40_1234, 0x8_0F08));
        // 32-bit: four bytes.
        let mut full = FullRegisters { rip: 0x7000_0010, ..FullRegisters::default() };
        full.gpr[4] = 0x1F_FE00;
        at_call_return(&mut full, false, false, &mut |_| Some(0x40_1000));
        assert_eq!((full.rip, full.gpr[4]), (0x40_1000, 0x1F_FE04));
        // Not readable: as it was.
        let mut full = FullRegisters { rip: 0x7000_0010, ..FullRegisters::default() };
        at_call_return(&mut full, true, false, &mut |_| None);
        assert_eq!(full.rip, 0x7000_0010);
        // ARM64: the link register; the stack pointer stays.
        let mut full = FullRegisters { arm64_pc: 0x7000_0010, arm64_sp: 0x8_0000, ..FullRegisters::default() };
        full.arm64_x[30] = 0x40_2000;
        at_call_return(&mut full, true, true, &mut |_| None);
        assert_eq!((full.arm64_pc, full.arm64_sp), (0x40_2000, 0x8_0000));
    }

    #[test]
    fn as_dyn_passes_every_method_on() {
        // Each method of the trait has its forwarding in `AsDyn`: one the
        // trait gains and `AsDyn` lacks would answer with its default.
        // A Windows checkout (Git's autocrlf) has CRLF line ends (#417).
        let source = include_str!("memory.rs").replace("\r\n", "\n");
        let section = |start: &str| {
            let from = source.find(start).unwrap();
            let body = &source[from..];
            let end = body.find("\n}\n").unwrap();
            body[..end].matches("\n    fn ").count()
        };
        let trait_methods = section("pub trait GuestMemory {");
        let forwarded = section("impl<M: GuestMemory + ?Sized> GuestMemory for AsDyn<'_, M> {");
        assert!(trait_methods > 50);
        assert_eq!(trait_methods, forwarded);
    }

    #[test]
    fn a_range_past_a_32_bit_programs_memory_is_refused_before_any_page_is_asked() {
        // Paint's 8,570,923,464-byte read (#336): no 32-bit program has
        // that much, and not one page is made for it.
        let mut asked = Vec::new();
        assert!(!range_usable(0x0040_0000, 8_570_923_464, 1 << 32, |page| {
            asked.push(page);
            true
        }));
        assert!(asked.is_empty());
        // Nor a range that wraps around the end of the address space.
        assert!(!range_usable(u64::MAX - 0x10, 0x20, u64::MAX, |_| true));
        // Up to the end exactly is the program's.
        assert!(range_usable(0xFFFF_F000, 0x1000, 1 << 32, |_| true));
        assert!(!range_usable(0xFFFF_F000, 0x1001, 1 << 32, |_| true));
    }

    #[test]
    fn a_range_is_asked_page_by_page_and_not_past_the_first_missing_one() {
        // Two pages there, then a hole: a long read stops at the hole,
        // asking no page after it.
        let mut asked = Vec::new();
        let there = |page: u64| page < 0x3000;
        assert!(!range_usable(0x1800, 0x7000_0000, 1 << 32, |page| {
            asked.push(page);
            there(page)
        }));
        assert_eq!(asked, [0x1000, 0x2000, 0x3000]);
        // Within the pages there: every page the bytes touch, once.
        let mut asked = Vec::new();
        assert!(range_usable(0x1FFF, 2, 1 << 32, |page| {
            asked.push(page);
            there(page)
        }));
        assert_eq!(asked, [0x1000, 0x2000]);
        // Nothing to read: no page.
        assert!(range_usable(0x5000, 0, 1 << 32, |_| false));
    }

    /// `first_free` as the bare-metal kernel did it before #220: all the
    /// ranges looked through again after each one stepped over.
    fn first_free_slowly(reserved: &[(u64, u64)], from: u64, size: u64, limit: u64) -> Option<u64> {
        let mut start = from;
        loop {
            if start + size > limit {
                return None;
            }
            match reserved.iter().filter(|&&(s, e)| start < e && start + size > s).map(|&(_, e)| e).max() {
                None => return Some(start),
                Some(end) => start = (end + 0xFFFF) & !0xFFFF,
            }
        }
    }

    #[test]
    fn a_large_address_aware_32_bit_process_has_4_gib() {
        // #250: 3 GiB at most, and nothing above the thunks found.
        assert_eq!(user_end(false, false), 0xC000_0000);
        assert_eq!(user_end(false, true), 0xFFFF_0000, "as under WOW64");
        assert_eq!(user_end(true, false), 0xFFFF_0000);
        // mozglue's VirtualAlloc(0xF0DE0000, 64 KiB): below the end.
        assert!(0xF0DE_0000u64 + 0x1_0000 <= user_end(false, true));
        // xul's 1 GiB reservation, with no 1 GiB hole left below the
        // thunks (images and heaps there): above 2 GiB, for a
        // large-address-aware process only, whose system images are out of
        // the way.
        let thunks = u64::from(crate::iat::THUNK_BASE);
        let images = |aware: bool| system_images32_for(aware).map(|(base, size, _)| (u64::from(base), u64::from(base) + u64::from(size)));
        let reserved = |aware: bool| [[(0x40_0000, 0x5000_0000), (0x6000_0000, 0x6800_0000), (thunks, thunks + 0x10_0000)].as_slice(), &images(aware)].concat();
        assert_eq!(first_free32(&reserved(false), 0x1000_0000, 0x4000_0000, thunks, false), None);
        assert_eq!(first_free32(&reserved(true), 0x1000_0000, 0x4000_0000, thunks, true), Some(0x8000_0000));
        // Two of them: the upper 2 GiB is whole but for NTDLL's image.
        let mut taken = reserved(true);
        taken.push((0x8000_0000, 0xC000_0000));
        assert_eq!(first_free32(&taken, 0x1000_0000, 0x3FF0_0000, thunks, true), Some(0xC000_0000));
        // Room below the thunks is still taken first.
        assert_eq!(first_free32(&reserved(true), 0x1000_0000, 0x1_0000, thunks, true), Some(0x5000_0000));
        // KERNEL32 and the rest moved below 2 GiB, and back.
        assert_eq!(system_handle32(KERNEL32_HANDLE32, false), KERNEL32_HANDLE32);
        let moved = system_handle32(KERNEL32_HANDLE32, true);
        assert!(moved < 0x8000_0000 && moved >= SYSTEM_SPAN32_LARGE);
        assert_eq!(system_handle32_of(moved, true), KERNEL32_HANDLE32);
        assert_eq!(system_handle32(0xBFF6_0000, true), 0x79F6_0000, "USER32's");
        assert_eq!(system_handle32(NTDLL_HANDLE, true), NTDLL_HANDLE);
        assert_eq!(system_handle32_of(0x5000_0000, true), 0x5000_0000);
    }

    #[test]
    fn a_free_range_is_found_as_before() {
        let reserved = [(0x1000_0000, 0x1010_0000), (0x1010_0000, 0x1010_3000), (0x1012_0000, 0x1013_0000), (0x1020_0000, 0x1021_0000), (0x0F00_0000, 0x1000_1000)];
        assert_eq!(first_free(&reserved, 0x1000_0000, 0x1_0000, 0xFFF0_0000), Some(0x1011_0000), "the 64 KiB gap after the stack and TEB");
        assert_eq!(first_free(&reserved, 0x1000_0000, 0x2_0000, 0xFFF0_0000), Some(0x1013_0000), "too small: on to the next");
        assert_eq!(first_free(&reserved, 0x1013_0000, 0x1000, 0xFFF0_0000), Some(0x1013_0000), "the place asked for, when free");
        assert_eq!(first_free(&reserved, 0x1000_0000, 0x10_0000, 0x1020_0000), None, "not below the limit");
        assert_eq!(first_free(&[], 0x2000, 0x1000, 0x3000), Some(0x2000));
        assert_eq!(first_free(&[], u64::MAX - 0x10, 0x1000, u64::MAX), None, "no overflow");
        // The same answers as the old search, on ranges of all kinds
        // (overlapping, nested, unaligned).
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..300 {
            let reserved: Vec<(u64, u64)> = (0..next() % 40)
                .map(|_| {
                    let start = 0x1000_0000 + (next() % 0x80) * 0x8000;
                    (start, start + (next() % 0x8 + 1) * 0x6000)
                })
                .collect();
            let (from, size) = (0x1000_0000 + (next() % 0x40) * 0x1000, 0x1000 + (next() % 0x20) * 0x1000);
            for limit in [0x1040_0000, 0x1100_0000] {
                assert_eq!(first_free(&reserved, from, size, limit), first_free_slowly(&reserved, from, size, limit), "{reserved:x?} from {from:#x} size {size:#x}");
            }
        }
    }

    #[test]
    fn a_free_range_is_found_quickly_among_thousands() {
        // 3,000 thread stacks one after another (VLC on bare metal made
        // several a second): one search steps over each once.
        let reserved: Vec<(u64, u64)> = (0..3000u64).map(|i| (0x1000_0000 + i * 0x11_0000, 0x1000_0000 + i * 0x11_0000 + 0x10_3000)).collect();
        let started = std::time::Instant::now();
        for _ in 0..20 {
            assert_eq!(first_free(&reserved, 0x1000_0000, 0x10_0000, 0xFFF0_0000), Some(0x1000_0000 + 3000 * 0x11_0000));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn long_strings_are_read_whole_and_stop_at_unmapped_memory() {
        /// Two mapped pages, 0x1000-0x2FFF.
        struct Pages(Vec<u8>);
        impl GuestMemory for Pages {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                let start = (va as usize).checked_sub(0x1000)?;
                self.0.get(start..start + len).map(<[u8]>::to_vec)
            }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
                None
            }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
                None
            }
        }
        let mut bytes = vec![b'a'; 0x2000];
        bytes[0x1800] = 0;
        let mut memory = Pages(bytes);
        assert_eq!(read_long_cstr(&mut memory, 0x1010).len(), 0x17F0);
        assert_eq!(read_cstr(&mut memory, 0x1010).len(), 4096);
        // No terminator before the end of what is mapped.
        assert_eq!(read_long_cstr(&mut memory, 0x2900).len(), 0x700);
    }

    #[test]
    fn a_fill_of_gigabytes_writes_what_is_mapped_in_pieces_and_then_fails() {
        // memset/RtlZeroMemory with a length the program got wrong (#348):
        // no 4 GiB buffer of OTW's, the memory there filled, then None.
        let mut memory = TestWindow::new(0x1000, 0x30000);
        assert_eq!(memory.fill_bytes(0x1000, 0xAA, 0xFFFF_FFFF), None);
        assert_eq!(memory.largest, FILL_PIECE);
        assert!(memory.bytes[..0x30000].iter().all(|&b| b == 0xAA));
        // A fill within the memory: exactly its bytes, the rest left.
        let mut memory = TestWindow::new(0x1000, 0x30000);
        assert_eq!(memory.fill_bytes(0x1003, 7, 0x1_0005), Some(()));
        assert_eq!(memory.bytes[2], 0);
        assert!(memory.bytes[3..0x1_0008].iter().all(|&b| b == 7));
        assert_eq!(memory.bytes[0x1_0008], 0);
        // Nothing to fill: nothing written.
        assert_eq!(memory.fill_bytes(0x9999_0000, 1, 0), Some(()));
        // Past the end of a 32-bit address space: refused.
        assert_eq!(memory.fill_bytes_at(0xFFFF_F000, 0, 0x2000), None);
    }

    #[test]
    fn a_32_bit_process_has_pe32_headers_at_its_system_dll_handles() {
        // mozglue reads NTDLL's headers at its module handle and checks
        // MZ, PE, the PE32 magic and SizeOfImage >= 0x138 (#172).
        let bases: Vec<u32> = system_images32().iter().map(|image| image.0).collect();
        assert_eq!(bases, [NTDLL_HANDLE, KERNEL32_HANDLE32, KERNELBASE_HANDLE32, WIN32U_HANDLE32, USER32_HANDLE32, comctl32::COMCTL32_HANDLE32]);
        for (base, size, headers) in system_images32() {
            let image = super::super::pe::PeImage::parse(headers.clone()).expect("headers parse");
            assert_eq!(image.machine, super::super::pe::IMAGE_FILE_MACHINE_I386);
            assert!(!image.is64);
            assert_eq!((image.image_base, image.size_of_image), (base, size));
            assert!(image.size_of_image >= 0x138);
            assert_eq!(&headers[0x98..0x9A], &0x10Bu16.to_le_bytes());
            assert_eq!(base % 0x1_0000, 0);
        }
    }

    #[test]
    fn shared_user_data_says_the_version() {
        let page = shared_user_data(6, 1, 7601);
        let at = |offset: usize| u32::from_le_bytes(page[offset..offset + 4].try_into().unwrap());
        assert_eq!((at(0x26C), at(0x270), at(0x260)), (6, 1, 7601));
        assert_eq!(page[0x268], 1);
        let root: Vec<u16> = page[0x30..0x44].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16_lossy(&root), "C:\\WINDOWS");
    }

    #[test]
    fn shared_user_data_says_the_machine() {
        // ImageNumberLow and ImageNumberHigh: what NSIS's IsNativeAMD64
        // reads (`*0x7FFE002E(&i2)`) in a 32-bit installer when there is
        // no IsWow64Process2 (Firefox's stub installer, #146).
        let half = |page: &[u8], at: usize| u16::from_le_bytes([page[at], page[at + 1]]);
        let x64 = shared_user_data(10, 0, 19045);
        assert_eq!((half(&x64, 0x2C), half(&x64, 0x2E)), (0x8664, 0x8664));
        let arm64 = shared_user_data_for(0xAA64, 10, 0, 19045);
        assert_eq!((half(&arm64, 0x2C), half(&arm64, 0x2E)), (0xAA64, 0xAA64));
    }

    #[test]
    fn shared_memory_zero_clears_exact_ranges_across_host_pages() {
        let size = 128 * 1024;
        let mem = SharedMemory::new(size).expect("SharedMemory::new(128 KiB)");
        assert_eq!(mem.len(), size);

        // Span crossing multiple 4 KiB and 16 KiB pages, with unaligned edges.
        unsafe { std::ptr::write_bytes(mem.pointer(0), 0xAA, size) };
        mem.zero(100, 90_000);
        let bytes = mem.read(0, size);
        assert!(bytes[..100].iter().all(|&b| b == 0xAA), "prefix before zeroed span stays 0xAA");
        assert!(
            bytes[100..90_100].iter().all(|&b| b == 0),
            "every byte in zero(100, 90_000) must be 0, first non-zero at {:?}",
            bytes[100..90_100].iter().position(|&b| b != 0).map(|i| 100 + i)
        );
        assert!(bytes[90_100..].iter().all(|&b| b == 0xAA), "suffix after zeroed span stays 0xAA");

        // A single 4 KiB guest page at offset 0 (sub-page on 16 KiB hosts).
        unsafe { std::ptr::write_bytes(mem.pointer(0), 0xAA, size) };
        mem.zero(0, 4096);
        let bytes = mem.read(0, size);
        assert!(
            bytes[..4096].iter().all(|&b| b == 0),
            "every byte in zero(0, 4096) must be 0, first non-zero at {:?}",
            bytes[..4096].iter().position(|&b| b != 0)
        );
        assert!(bytes[4096..].iter().all(|&b| b == 0xAA), "bytes past 4096 stay 0xAA");
    }

    #[test]
    fn synthetic_arm64_ntdll_and_kernel32_images_emit_16_byte_br_x16_stubs() {
        use crate::pe::{PeArch, PeImage, IMAGE_FILE_MACHINE_ARM64};

        let ntdll = ntdll_image64_for(IMAGE_FILE_MACHINE_ARM64);
        let parsed_ntdll = PeImage::parse(ntdll).unwrap();
        assert_eq!(parsed_ntdll.arch(), Some(PeArch::Arm64));
        assert!(parsed_ntdll.is_arm64());

        let k32 = kernel32_image64_for(
            IMAGE_FILE_MACHINE_ARM64,
            &[("VirtualAlloc", 0x5000_0020), ("ExitProcess", 0x5000_0010)],
        );
        let parsed_k32 = PeImage::parse(k32.clone()).unwrap();
        assert_eq!(parsed_k32.arch(), Some(PeArch::Arm64));
        let exports = parsed_k32.export_directory.as_ref().unwrap();
        let exit_rva = exports.rva_for_name("ExitProcess").unwrap() as usize;
        let valloc_rva = exports.rva_for_name("VirtualAlloc").unwrap() as usize;
        assert_eq!(valloc_rva - exit_rva, 16);

        for (rva, expected) in [(exit_rva, 0x5000_0010u64), (valloc_rva, 0x5000_0020u64)] {
            let ldr = u32::from_le_bytes(k32[rva..rva + 4].try_into().unwrap());
            let br = u32::from_le_bytes(k32[rva + 4..rva + 8].try_into().unwrap());
            let target = u64::from_le_bytes(k32[rva + 8..rva + 16].try_into().unwrap());
            assert_eq!(ldr, 0x5800_0050);
            assert_eq!(br, 0xD61F_0200);
            assert_eq!(target, expected);
        }
    }

    /// Pages at whole addresses; a read or write touching a page that is
    /// not there fails whole, as a real backend's does.
    #[derive(Default)]
    struct Paged(std::collections::BTreeMap<u64, Vec<u8>>);

    impl Paged {
        fn with(pages: &[u64]) -> Paged {
            Paged(pages.iter().map(|&page| (page, vec![0; 0x1000])).collect())
        }
    }

    impl GuestMemory for Paged {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.read_bytes_at(u64::from(va), len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.write_bytes_at(u64::from(va), bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            (0..len as u64).map(|i| self.0.get(&((va + i) & !0xFFF)).map(|page| page[((va + i) & 0xFFF) as usize])).collect()
        }
        fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            if (0..bytes.len() as u64).any(|i| !self.0.contains_key(&((va + i) & !0xFFF))) {
                return None;
            }
            for (i, &byte) in bytes.iter().enumerate() {
                let at = va + i as u64;
                self.0.get_mut(&(at & !0xFFF)).unwrap()[(at & 0xFFF) as usize] = byte;
            }
            Some(())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    #[test]
    fn whole_addresses_reach_memory_above_4_gib_and_not_its_low_half() {
        // (#1919: the 64-bit MSYS2 runtime's heap at 0x8_0000_0000.)
        let high = 0x8_0000_0000u64;
        let mut m = Paged::with(&[0, high]);
        assert_eq!(m.write_u32_at(high + 8, 0x1234_5678), Some(()));
        assert_eq!(m.write_u64_at(high + 16, 0x1_2345_6789), Some(()));
        assert_eq!(m.write_ptr_at(high + 24, high + 0x40), Some(()));
        assert_eq!((m.read_u16_at(high + 8), m.read_u32_at(high + 8)), (Some(0x5678), Some(0x1234_5678)));
        assert_eq!((m.read_u64_at(high + 16), m.read_ptr_at(high + 24)), (Some(0x1_2345_6789), Some(high + 0x40)));
        assert!(m.0[&0].iter().all(|&b| b == 0), "the low half was written");
        // Below 4 GiB each is the 32-bit access.
        assert_eq!(m.write_u32_at(8, 5), Some(()));
        assert_eq!(m.read_u32(8), Some(5));
        // Strings, a C string ending just before a page that is not there
        // read whole.
        assert_eq!(write_cstr_at(&mut m, high + 0x100, b"bash.exe"), Some(()));
        assert_eq!(read_cstr_at(&mut m, high + 0x100), b"bash.exe");
        let _ = m.write_bytes_at(high + 0xFFA, b"end\0");
        assert_eq!(read_cstr_at(&mut m, high + 0xFFA), b"end");
        assert_eq!(read_long_cstr_at(&mut m, high + 0xFFA), b"end");
        assert_eq!(m.read_u32_at(high + 0xFFE), None);
    }
}
