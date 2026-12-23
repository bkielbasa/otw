//! OTW's boot stub (#1782): the UEFI program a packed kernel is. The
//! firmware (or a kernel trying an update, which starts the staged kernel
//! the same way) loads it; it finds the kernel deflated in its own image
//! (the `.otwkrnl` section `otw-disk pack-kernel` added), inflates it into
//! pool memory, checks its Adler-32, and starts it with UEFI LoadImage and
//! StartImage as if the firmware had loaded it from the stub's own file:
//! the same device (so the kernel finds its ESP), the same file path, the
//! same load options (`OTW-TRIAL` for a kernel on trial). It returns only
//! when the kernel could not be started, with why: the firmware then tries
//! its next boot option, and a kernel trying an update rolls it back.
//!
//! Packed, a kernel takes half the room on the ESP, which is what lets a
//! 40 MiB ESP (every image before #1782) hold the installed kernel and an
//! update beside it.

#![no_std]
#![no_main]

use core::ffi::c_void;

#[path = "../../../crates/otw-fs/src/update/unpack.rs"]
#[allow(dead_code)]
mod unpack;

type Handle = *mut c_void;
type Status = usize;

const SUCCESS: Status = 0;
/// EFI_LOAD_ERROR, EFI_OUT_OF_RESOURCES, EFI_VOLUME_CORRUPTED.
const LOAD_ERROR: Status = (1 << 63) | 1;
const OUT_OF_RESOURCES: Status = (1 << 63) | 9;
const CORRUPTED: Status = (1 << 63) | 10;
/// EfiLoaderData.
const LOADER_DATA: u32 = 2;

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const LOADED_IMAGE_GUID: Guid = Guid(0x5b1b31a1, 0x9562, 0x11d2, [0x8e, 0x3f, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const DEVICE_PATH_GUID: Guid = Guid(0x09576e91, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

#[repr(C)]
struct TableHeader {
    signature: u64,
    revision: u32,
    header_size: u32,
    crc32: u32,
    reserved: u32,
}

#[repr(C)]
pub struct SystemTable {
    header: TableHeader,
    firmware_vendor: *const u16,
    firmware_revision: u32,
    console_in_handle: Handle,
    con_in: *mut c_void,
    console_out_handle: Handle,
    con_out: *mut TextOutput,
    standard_error_handle: Handle,
    std_err: *mut c_void,
    runtime_services: *mut c_void,
    boot_services: *mut BootServices,
}

#[repr(C)]
struct TextOutput {
    reset: usize,
    output_string: unsafe extern "efiapi" fn(*mut TextOutput, *const u16) -> Status,
}

#[repr(C)]
struct BootServices {
    header: TableHeader,
    raise_tpl: usize,
    restore_tpl: usize,
    allocate_pages: usize,
    free_pages: usize,
    get_memory_map: usize,
    allocate_pool: unsafe extern "efiapi" fn(u32, usize, *mut *mut c_void) -> Status,
    free_pool: unsafe extern "efiapi" fn(*mut c_void) -> Status,
    create_event: usize,
    set_timer: usize,
    wait_for_event: usize,
    signal_event: usize,
    close_event: usize,
    check_event: usize,
    install_protocol_interface: usize,
    reinstall_protocol_interface: usize,
    uninstall_protocol_interface: usize,
    handle_protocol: unsafe extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status,
    reserved: usize,
    register_protocol_notify: usize,
    locate_handle: usize,
    locate_device_path: usize,
    install_configuration_table: usize,
    load_image: unsafe extern "efiapi" fn(bool, Handle, *const u8, *const c_void, usize, *mut Handle) -> Status,
    start_image: unsafe extern "efiapi" fn(Handle, *mut usize, *mut *mut u16) -> Status,
}

/// EFI_LOADED_IMAGE_PROTOCOL.
#[repr(C)]
struct LoadedImage {
    revision: u32,
    parent_handle: Handle,
    system_table: *mut SystemTable,
    device_handle: Handle,
    file_path: *const u8,
    reserved: *mut c_void,
    load_options_size: u32,
    load_options: *mut c_void,
    image_base: *mut c_void,
    image_size: u64,
}

/// Say `text` on the firmware's console.
unsafe fn say(system: *mut SystemTable, text: &str) {
    let out = (*system).con_out;
    if out.is_null() {
        return;
    }
    let mut wide = [0u16; 160];
    let mut n = 0;
    for unit in text.encode_utf16().chain("\r\n".encode_utf16()) {
        if n + 1 < wide.len() {
            wide[n] = unit;
            n += 1;
        }
    }
    ((*out).output_string)(out, wide.as_ptr());
}

/// A device path's length, its end node included (at most `limit`).
unsafe fn path_length(path: *const u8, limit: usize) -> Option<usize> {
    let mut length = 0usize;
    loop {
        let kind = *path.add(length);
        let node = u16::from_le_bytes([*path.add(length + 2), *path.add(length + 3)]) as usize;
        if node < 4 || length + node > limit {
            return None;
        }
        length += node;
        if kind == 0x7F && *path.add(length - node + 1) == 0xFF {
            return Some(length);
        }
    }
}

#[no_mangle]
pub extern "efiapi" fn efi_main(image: Handle, system: *mut SystemTable) -> Status {
    // SAFETY: the firmware's tables, as the UEFI specification lays them out.
    unsafe {
        let status = start(image, system);
        say(system, "OTW: the kernel packed in this boot file could not be started.");
        status
    }
}

unsafe fn start(image: Handle, system: *mut SystemTable) -> Status {
    let boot = (*system).boot_services;
    let mut loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut loaded) != SUCCESS || loaded.is_null() {
        return LOAD_ERROR;
    }
    let loaded = &*(loaded as *const LoadedImage);
    // This program as loaded: the kernel's section is mapped in it.
    let this = core::slice::from_raw_parts(loaded.image_base as *const u8, loaded.image_size as usize);
    let Some((at, len)) = unpack::section(this, &unpack::SECTION, true) else {
        say(system, "OTW: this boot file has no kernel in it.");
        return LOAD_ERROR;
    };
    let section = &this[at..at + len];
    let Some(header) = unpack::Header::parse(section) else {
        say(system, "OTW: the packed kernel's header is broken.");
        return CORRUPTED;
    };
    let size = header.size as usize;
    let mut memory: *mut c_void = core::ptr::null_mut();
    if ((*boot).allocate_pool)(LOADER_DATA, size, &mut memory) != SUCCESS || memory.is_null() {
        say(system, "OTW: no memory to unpack the kernel into.");
        return OUT_OF_RESOURCES;
    }
    let kernel = core::slice::from_raw_parts_mut(memory as *mut u8, size);
    let stream = &section[unpack::HEADER..unpack::HEADER + header.packed as usize];
    if unpack::inflate(stream, kernel) != Ok(size) || unpack::adler32(kernel) != header.adler32 {
        ((*boot).free_pool)(memory);
        say(system, "OTW: the packed kernel is damaged (it does not inflate to the kernel packed).");
        return CORRUPTED;
    }
    // The device's path, then this program's file path: the kernel is
    // loaded as if from this file.
    let mut path = [0u8; 2048];
    let mut length = 0;
    let mut device_path: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(loaded.device_handle, &DEVICE_PATH_GUID, &mut device_path) == SUCCESS && !device_path.is_null() {
        if let Some(n) = path_length(device_path as *const u8, 1024) {
            // Without its end node.
            core::ptr::copy_nonoverlapping(device_path as *const u8, path.as_mut_ptr(), n - 4);
            length = n - 4;
        }
    }
    match (!loaded.file_path.is_null()).then(|| path_length(loaded.file_path, 1020)).flatten() {
        Some(n) => {
            core::ptr::copy_nonoverlapping(loaded.file_path, path.as_mut_ptr().add(length), n);
            length += n;
        }
        None => {
            path[length..length + 4].copy_from_slice(&[0x7F, 0xFF, 4, 0]);
            length += 4;
        }
    }
    let _ = length;
    let mut child: Handle = core::ptr::null_mut();
    let status = ((*boot).load_image)(false, image, path.as_ptr(), memory, size, &mut child);
    // The firmware has its own copy now.
    ((*boot).free_pool)(memory);
    if status != SUCCESS || child.is_null() {
        say(system, "OTW: the firmware did not load the unpacked kernel.");
        return if status == SUCCESS { LOAD_ERROR } else { status };
    }
    let mut child_loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(child, &LOADED_IMAGE_GUID, &mut child_loaded) == SUCCESS && !child_loaded.is_null() {
        let child_loaded = &mut *(child_loaded as *mut LoadedImage);
        child_loaded.load_options = loaded.load_options;
        child_loaded.load_options_size = loaded.load_options_size;
    }
    let status = ((*boot).start_image)(child, core::ptr::null_mut(), core::ptr::null_mut());
    if status == SUCCESS {
        LOAD_ERROR
    } else {
        status
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
