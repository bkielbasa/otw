#![cfg_attr(test, allow(dead_code))]

//! The little of UEFI the kernel uses before it owns the machine: the
//! graphics output protocol (the framebuffer), the memory map, and
//! ExitBootServices. Layouts from the UEFI specification (2.10).

use core::ffi::c_void;

pub type Handle = *mut c_void;
pub type Status = usize;

pub const SUCCESS: Status = 0;

#[repr(C)]
pub struct TableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
pub struct SystemTable {
    pub header: TableHeader,
    pub firmware_vendor: *const u16,
    pub firmware_revision: u32,
    pub console_in_handle: Handle,
    pub con_in: *mut c_void,
    pub console_out_handle: Handle,
    pub con_out: *mut SimpleTextOutput,
    pub standard_error_handle: Handle,
    pub std_err: *mut c_void,
    pub runtime_services: *mut RuntimeServices,
    pub boot_services: *mut BootServices,
    pub number_of_table_entries: usize,
    pub configuration_table: *mut c_void,
}

#[repr(C)]
pub struct SimpleTextOutput {
    pub reset: usize,
    pub output_string: unsafe extern "efiapi" fn(*mut SimpleTextOutput, *const u16) -> Status,
}

#[repr(C)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

pub const GRAPHICS_OUTPUT_GUID: Guid = Guid(0x9042a9de, 0x23dc, 0x4a38, [0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a]);
pub const PCI_ROOT_BRIDGE_IO_GUID: Guid = Guid(0x2f707ebb, 0x4a1a, 0x11d4, [0x9a, 0x38, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d]);
/// EFI_EDID_ACTIVE_PROTOCOL and EFI_EDID_DISCOVERED_PROTOCOL (UEFI 2.x,
/// 12.9): the EDID of the display the firmware's graphics drive.
pub const EDID_ACTIVE_GUID: Guid = Guid(0xbd8c1056, 0x9f36, 0x44ec, [0x92, 0xa8, 0xa6, 0x33, 0x7f, 0x81, 0x79, 0x86]);
pub const EDID_DISCOVERED_GUID: Guid = Guid(0x1c0c34f6, 0xd380, 0x41fa, [0xa0, 0x49, 0x8a, 0xd0, 0x6c, 0x1a, 0x66, 0xaa]);

#[repr(C)]
pub struct Time {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub pad1: u8,
    pub nanosecond: u32,
    pub time_zone: i16,
    pub daylight: u8,
    pub pad2: u8,
}

#[repr(C)]
pub struct RuntimeServices {
    pub header: TableHeader,
    pub get_time: unsafe extern "efiapi" fn(*mut Time, *mut c_void) -> Status,
    set_time: usize,
    get_wakeup_time: usize,
    set_wakeup_time: usize,
    set_virtual_address_map: usize,
    convert_pointer: usize,
    /// (name, vendor, attributes out, size in and out, data)
    pub get_variable: unsafe extern "efiapi" fn(*const u16, *const Guid, *mut u32, *mut usize, *mut c_void) -> Status,
    get_next_variable_name: usize,
    /// (name, vendor, attributes, size, data)
    pub set_variable: unsafe extern "efiapi" fn(*const u16, *const Guid, u32, usize, *const c_void) -> Status,
}

/// EFI_GLOBAL_VARIABLE: the vendor of `Boot####` and `BootOrder`.
pub const GLOBAL_VARIABLE_GUID: Guid = Guid(0x8be4df61, 0x93ca, 0x11d2, [0xaa, 0x0d, 0x00, 0xe0, 0x98, 0x03, 0x2b, 0x8c]);
/// EFI_NOT_FOUND: the high bit and 14.
const NOT_FOUND: Status = 1 << (usize::BITS - 1) | 14;

/// Read the firmware's global variable `name` into `buffer`, before
/// ExitBootServices: `Ok(Some(bytes))`, `Ok(None)` when there is no such
/// variable, `Err` when it cannot be read (or does not fit).
pub unsafe fn global_variable(system: *mut SystemTable, name: &str, buffer: &mut [u8]) -> Result<Option<usize>, Status> {
    let runtime = (*system).runtime_services;
    if runtime.is_null() {
        return Err(1);
    }
    let name = wide_path(name);
    let mut size = buffer.len();
    match ((*runtime).get_variable)(name.as_ptr(), &GLOBAL_VARIABLE_GUID, core::ptr::null_mut(), &mut size, buffer.as_mut_ptr() as *mut c_void) {
        SUCCESS if size <= buffer.len() => Ok(Some(size)),
        NOT_FOUND => Ok(None),
        status => Err(status.max(1)),
    }
}

/// Write the firmware's global variable `name` with `attributes`, before
/// ExitBootServices (the kernel calls no firmware service after).
pub unsafe fn set_global_variable(system: *mut SystemTable, name: &str, attributes: u32, data: &[u8]) -> Status {
    let runtime = (*system).runtime_services;
    if runtime.is_null() {
        return 1;
    }
    let name = wide_path(name);
    ((*runtime).set_variable)(name.as_ptr(), &GLOBAL_VARIABLE_GUID, attributes, data.len(), data.as_ptr() as *const c_void)
}

/// Whether the firmware has a file system on the GPT partition `guid`
/// (the partition is in this computer, and a firmware can start a file
/// from it): looked for among the handles with a file system, by their
/// device paths.
#[cfg(not(test))]
pub unsafe fn partition_there(system: *mut SystemTable, guid: &[u8; 16]) -> bool {
    const BY_PROTOCOL: u32 = 2;
    let boot = (*system).boot_services;
    let mut count = 0usize;
    let mut handles: *mut Handle = core::ptr::null_mut();
    if ((*boot).locate_handle_buffer)(BY_PROTOCOL, &SIMPLE_FILE_SYSTEM_GUID, core::ptr::null_mut(), &mut count, &mut handles) != SUCCESS || handles.is_null() {
        return false;
    }
    let mut there = false;
    for i in 0..count {
        let mut path: *mut c_void = core::ptr::null_mut();
        if ((*boot).handle_protocol)(*handles.add(i), &DEVICE_PATH_GUID, &mut path) != SUCCESS || path.is_null() {
            continue;
        }
        // The nodes up to the end node, at most 1 KiB.
        let start = path as *const u8;
        let mut length = 0usize;
        while length + 4 <= 1024 {
            let kind = *start.add(length);
            let node = core::ptr::read_unaligned(start.add(length + 2) as *const u16) as usize;
            if node < 4 || length + node > 1024 {
                break;
            }
            length += node;
            if kind == 0x7F {
                break;
            }
        }
        if otw_vm::filesystem::device_path_partition(core::slice::from_raw_parts(start, length)) == Some(*guid) {
            there = true;
            break;
        }
    }
    let _ = ((*boot).free_pool)(handles as *mut c_void);
    there
}

#[repr(C)]
pub struct BootServices {
    pub header: TableHeader,
    raise_tpl: usize,
    restore_tpl: usize,
    allocate_pages: usize,
    free_pages: usize,
    pub get_memory_map: unsafe extern "efiapi" fn(*mut usize, *mut u8, *mut usize, *mut usize, *mut u32) -> Status,
    pub allocate_pool: unsafe extern "efiapi" fn(u32, usize, *mut *mut c_void) -> Status,
    pub free_pool: unsafe extern "efiapi" fn(*mut c_void) -> Status,
    create_event: usize,
    set_timer: usize,
    wait_for_event: usize,
    signal_event: usize,
    close_event: usize,
    check_event: usize,
    install_protocol_interface: usize,
    reinstall_protocol_interface: usize,
    uninstall_protocol_interface: usize,
    pub handle_protocol: unsafe extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status,
    reserved: usize,
    register_protocol_notify: usize,
    locate_handle: usize,
    locate_device_path: usize,
    install_configuration_table: usize,
    pub load_image: unsafe extern "efiapi" fn(bool, Handle, *const u8, *const c_void, usize, *mut Handle) -> Status,
    pub start_image: unsafe extern "efiapi" fn(Handle, *mut usize, *mut *mut u16) -> Status,
    exit: usize,
    unload_image: usize,
    pub exit_boot_services: unsafe extern "efiapi" fn(Handle, usize) -> Status,
    get_next_monotonic_count: usize,
    stall: usize,
    pub set_watchdog_timer: unsafe extern "efiapi" fn(usize, u64, usize, *const u16) -> Status,
    pub connect_controller: unsafe extern "efiapi" fn(Handle, *const Handle, *const c_void, bool) -> Status,
    disconnect_controller: usize,
    open_protocol: usize,
    close_protocol: usize,
    open_protocol_information: usize,
    protocols_per_handle: usize,
    pub locate_handle_buffer: unsafe extern "efiapi" fn(u32, *const Guid, *mut c_void, *mut usize, *mut *mut Handle) -> Status,
    pub locate_protocol: unsafe extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

pub const LOADED_IMAGE_GUID: Guid = Guid(0x5b1b31a1, 0x9562, 0x11d2, [0x8e, 0x3f, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const DEVICE_PATH_GUID: Guid = Guid(0x09576e91, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
pub const SIMPLE_FILE_SYSTEM_GUID: Guid = Guid(0x964e5b22, 0x6459, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

/// EFI_LOADED_IMAGE_PROTOCOL, as far as the device the kernel was loaded
/// from and its load options.
#[repr(C)]
pub struct LoadedImage {
    pub revision: u32,
    pub parent_handle: Handle,
    pub system_table: *mut SystemTable,
    pub device_handle: Handle,
    pub file_path: *const u8,
    reserved: *mut c_void,
    pub load_options_size: u32,
    pub load_options: *mut c_void,
}

#[repr(C)]
pub struct SimpleFileSystem {
    pub revision: u64,
    pub open_volume: unsafe extern "efiapi" fn(*mut SimpleFileSystem, *mut *mut File) -> Status,
}

/// EFI_FILE_PROTOCOL.
#[repr(C)]
pub struct File {
    pub revision: u64,
    pub open: unsafe extern "efiapi" fn(*mut File, *mut *mut File, *const u16, u64, u64) -> Status,
    pub close: unsafe extern "efiapi" fn(*mut File) -> Status,
    delete: usize,
    pub read: unsafe extern "efiapi" fn(*mut File, *mut usize, *mut c_void) -> Status,
    pub write: unsafe extern "efiapi" fn(*mut File, *mut usize, *const c_void) -> Status,
    pub get_position: unsafe extern "efiapi" fn(*mut File, *mut u64) -> Status,
    pub set_position: unsafe extern "efiapi" fn(*mut File, u64) -> Status,
    get_info: usize,
    set_info: usize,
    pub flush: unsafe extern "efiapi" fn(*mut File) -> Status,
}

const MODE_READ: u64 = 1;
const MODE_WRITE: u64 = 2;
const MODE_CREATE: u64 = 0x8000_0000_0000_0000;
/// EfiLoaderData: pool memory for what the kernel reads.
const LOADER_DATA: u32 = 2;

/// The GPT partition GUID of the partition the kernel was loaded from
/// (from its device's device path), if the firmware says; and whether
/// that device is a USB one (a stick), if there is a path to tell from.
#[cfg(not(test))]
pub unsafe fn boot_partition(image: Handle, system: *mut SystemTable) -> (Option<[u8; 16]>, Option<bool>) {
    let boot = (*system).boot_services;
    let mut loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut loaded) != SUCCESS || loaded.is_null() {
        return (None, None);
    }
    let device = (*(loaded as *mut LoadedImage)).device_handle;
    let mut path: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(device, &DEVICE_PATH_GUID, &mut path) != SUCCESS || path.is_null() {
        return (None, None);
    }
    // The nodes up to the end node, at most 1 KiB.
    let start = path as *const u8;
    let mut length = 0usize;
    while length + 4 <= 1024 {
        let kind = *start.add(length);
        let node = core::ptr::read_unaligned(start.add(length + 2) as *const u16) as usize;
        if node < 4 || length + node > 1024 {
            break;
        }
        length += node;
        if kind == 0x7F {
            break;
        }
    }
    let path = core::slice::from_raw_parts(start, length);
    (otw_vm::filesystem::device_path_partition(path), otw_vm::filesystem::device_path_usb(path))
}

/// The partition the kernel was loaded from: its root directory.
unsafe fn boot_root(image: Handle, system: *mut SystemTable) -> Option<*mut File> {
    let boot = (*system).boot_services;
    let mut loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut loaded) != SUCCESS || loaded.is_null() {
        return None;
    }
    let device = (*(loaded as *mut LoadedImage)).device_handle;
    let mut fs: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(device, &SIMPLE_FILE_SYSTEM_GUID, &mut fs) != SUCCESS || fs.is_null() {
        return None;
    }
    let fs = fs as *mut SimpleFileSystem;
    let mut root: *mut File = core::ptr::null_mut();
    if ((*fs).open_volume)(fs, &mut root) != SUCCESS || root.is_null() {
        return None;
    }
    Some(root)
}

/// Whether the firmware gives file access to the partition the kernel
/// was loaded from (a file that cannot be read is then one of its own).
pub unsafe fn boot_files_open(image: Handle, system: *mut SystemTable) -> bool {
    match boot_root(image, system) {
        Some(root) => {
            ((*root).close)(root);
            true
        }
        None => false,
    }
}

/// `path` in UTF-16 with a NUL, for the firmware.
fn wide_path(path: &str) -> [u16; 64] {
    let mut name = [0u16; 64];
    for (slot, unit) in name.iter_mut().take(63).zip(path.encode_utf16()) {
        *slot = unit;
    }
    name
}

/// Open file `path` (`\EFI\...`) on the partition the kernel was loaded
/// from, call `f` with it, close it.
unsafe fn with_boot_file<T>(image: Handle, system: *mut SystemTable, path: &str, mode: u64, f: impl FnOnce(*mut File) -> Option<T>) -> Option<T> {
    let root = boot_root(image, system)?;
    let name = wide_path(path);
    let mut file: *mut File = core::ptr::null_mut();
    let opened = ((*root).open)(root, &mut file, name.as_ptr(), mode, 0);
    let mut result = None;
    if opened == SUCCESS && !file.is_null() {
        result = f(file);
        ((*file).close)(file);
    }
    ((*root).close)(root);
    result
}

/// Read the start of file `path` (`\EFI\...`) into `buffer` from the
/// partition the kernel was loaded from; how many bytes, or None.
pub unsafe fn read_boot_file(image: Handle, system: *mut SystemTable, path: &str, buffer: &mut [u8]) -> Option<usize> {
    with_boot_file(image, system, path, MODE_READ, |file| {
        let mut size = buffer.len();
        (((*file).read)(file, &mut size, buffer.as_mut_ptr() as *mut c_void) == SUCCESS).then_some(size.min(buffer.len()))
    })
}

/// Read all of file `path` into pool memory (freed with `free`): its
/// address and size.
pub unsafe fn read_whole_boot_file(image: Handle, system: *mut SystemTable, path: &str, largest: usize) -> Option<(*mut u8, usize)> {
    let boot = (*system).boot_services;
    with_boot_file(image, system, path, MODE_READ, |file| {
        // The end of the file is its size.
        let mut size = 0u64;
        if ((*file).set_position)(file, u64::MAX) != SUCCESS || ((*file).get_position)(file, &mut size) != SUCCESS {
            return None;
        }
        if size == 0 || size as usize > largest || ((*file).set_position)(file, 0) != SUCCESS {
            return None;
        }
        let mut memory: *mut c_void = core::ptr::null_mut();
        if ((*boot).allocate_pool)(LOADER_DATA, size as usize, &mut memory) != SUCCESS || memory.is_null() {
            return None;
        }
        let mut read = size as usize;
        if ((*file).read)(file, &mut read, memory) != SUCCESS || read != size as usize {
            ((*boot).free_pool)(memory);
            return None;
        }
        Some((memory as *mut u8, read))
    })
}

/// Give back pool memory.
pub unsafe fn free(system: *mut SystemTable, memory: *mut u8) {
    ((*(*system).boot_services).free_pool)(memory as *mut c_void);
}

/// Write `data` at the start of file `path` (made if need be), flushed.
/// The file keeps any length it had beyond `data` (callers write records
/// of one length).
pub unsafe fn write_boot_file(image: Handle, system: *mut SystemTable, path: &str, data: &[u8]) -> bool {
    with_boot_file(image, system, path, MODE_READ | MODE_WRITE | MODE_CREATE, |file| {
        let mut size = data.len();
        let written = ((*file).write)(file, &mut size, data.as_ptr() as *const c_void) == SUCCESS && size == data.len();
        (written && ((*file).flush)(file) == SUCCESS).then_some(())
    })
    .is_some()
}

/// Whether the kernel was started with load options `expected` (UTF-16,
/// as one kernel starts another; nothing is allocated: there is no heap
/// yet).
pub unsafe fn load_options_are(image: Handle, system: *mut SystemTable, expected: &str) -> bool {
    let boot = (*system).boot_services;
    let mut loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut loaded) != SUCCESS || loaded.is_null() {
        return false;
    }
    let loaded = &*(loaded as *const LoadedImage);
    if loaded.load_options.is_null() {
        return false;
    }
    let bytes = core::slice::from_raw_parts(loaded.load_options as *const u8, (loaded.load_options_size as usize).min(256));
    let mut units = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0);
    expected.encode_utf16().all(|e| units.next() == Some(e)) && units.next().is_none()
}

/// Start the kernel in `image_bytes` (a PE file in pool memory) as if the
/// firmware had loaded it from `path` on this kernel's partition, with
/// load options `options`. Returns only when it could not be started (or
/// gave up before taking the machine): why.
pub unsafe fn start_kernel(image: Handle, system: *mut SystemTable, image_bytes: (*mut u8, usize), path: &str, options: &'static [u16]) -> Status {
    let boot = (*system).boot_services;
    let mut loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut loaded) != SUCCESS || loaded.is_null() {
        return 1;
    }
    let device = (*(loaded as *mut LoadedImage)).device_handle;
    let mut device_path: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(device, &DEVICE_PATH_GUID, &mut device_path) != SUCCESS || device_path.is_null() {
        return 2;
    }
    // The device's path, then a file path node and the end node.
    let mut path_bytes = [0u8; 1024];
    let start = device_path as *const u8;
    let mut length = 0usize;
    loop {
        let kind = *start.add(length);
        let node = core::ptr::read_unaligned(start.add(length + 2) as *const u16) as usize;
        if kind == 0x7F || node < 4 || length + node > 768 {
            break;
        }
        core::ptr::copy_nonoverlapping(start.add(length), path_bytes.as_mut_ptr().add(length), node);
        length += node;
    }
    let name = wide_path(path);
    let units = name.iter().position(|&u| u == 0).unwrap_or(63) + 1;
    let node = 4 + units * 2;
    path_bytes[length] = 4; // media
    path_bytes[length + 1] = 4; // file path
    path_bytes[length + 2..length + 4].copy_from_slice(&(node as u16).to_le_bytes());
    for (i, unit) in name[..units].iter().enumerate() {
        path_bytes[length + 4 + i * 2..length + 6 + i * 2].copy_from_slice(&unit.to_le_bytes());
    }
    length += node;
    path_bytes[length..length + 4].copy_from_slice(&[0x7F, 0xFF, 4, 0]);
    let mut child: Handle = core::ptr::null_mut();
    let status = ((*boot).load_image)(false, image, path_bytes.as_ptr(), image_bytes.0 as *const c_void, image_bytes.1, &mut child);
    if status != SUCCESS || child.is_null() {
        return status.max(3);
    }
    let mut child_loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(child, &LOADED_IMAGE_GUID, &mut child_loaded) == SUCCESS && !child_loaded.is_null() {
        let child_loaded = &mut *(child_loaded as *mut LoadedImage);
        child_loaded.load_options = options.as_ptr() as *mut c_void;
        child_loaded.load_options_size = (options.len() * 2) as u32;
    }
    let status = ((*boot).start_image)(child, core::ptr::null_mut(), core::ptr::null_mut());
    status.max(4)
}

#[repr(C)]
pub struct GraphicsOutput {
    pub query_mode: unsafe extern "efiapi" fn(*mut GraphicsOutput, u32, *mut usize, *mut *const ModeInformation) -> Status,
    pub set_mode: unsafe extern "efiapi" fn(*mut GraphicsOutput, u32) -> Status,
    blt: usize,
    pub mode: *const GraphicsMode,
}

#[repr(C)]
pub struct GraphicsMode {
    pub max_mode: u32,
    pub mode: u32,
    pub info: *const ModeInformation,
    pub size_of_info: usize,
    pub frame_buffer_base: u64,
    pub frame_buffer_size: usize,
}

#[repr(C)]
pub struct ModeInformation {
    pub version: u32,
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    /// 0: RGB (red in the lowest byte), 1: BGR, 2: bit masks, 3: no framebuffer.
    pub pixel_format: u32,
    pub pixel_masks: [u32; 4],
    pub pixels_per_scan_line: u32,
}

#[repr(C)]
pub struct MemoryDescriptor {
    pub kind: u32,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub number_of_pages: u64,
    pub attribute: u64,
}


/// Print on the firmware console (before ExitBootServices).
pub unsafe fn print(system: *mut SystemTable, text: &str) {
    let out = (*system).con_out;
    if out.is_null() {
        return;
    }
    let mut buffer = [0u16; 128];
    let mut n = 0;
    for c in text.encode_utf16() {
        if c == b'\n' as u16 && n + 1 < buffer.len() {
            buffer[n] = b'\r' as u16;
            n += 1;
        }
        if n + 1 >= buffer.len() {
            break;
        }
        buffer[n] = c;
        n += 1;
    }
    buffer[n] = 0;
    ((*out).output_string)(out, buffer.as_ptr());
}

const ACPI_20_GUID: [u8; 16] = [0x71, 0xe8, 0x68, 0x88, 0xf1, 0xe4, 0xd3, 0x11, 0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81];
const ACPI_10_GUID: [u8; 16] = [0x30, 0x2d, 0x9d, 0xeb, 0x88, 0x2d, 0xd3, 0x11, 0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d];

const SMBIOS3_GUID: [u8; 16] = [0x44, 0x15, 0xfd, 0xf2, 0x94, 0x97, 0x2c, 0x4a, 0x99, 0x2e, 0xe5, 0xbb, 0xcf, 0x20, 0xe3, 0x94];
const SMBIOS_GUID: [u8; 16] = [0x31, 0x2d, 0x9d, 0xeb, 0x88, 0x2d, 0xd3, 0x11, 0x9a, 0x16, 0x00, 0x90, 0x27, 0x3f, 0xc1, 0x4d];

/// The processor the firmware's SMBIOS table describes (its 3.0 entry
/// point preferred), read while boot services still map it; what Windows
/// on ARM names the processor and its maker by (#1345). `map` is the
/// firmware's memory map (`descriptor_size` apart): nothing outside it is
/// read, and nothing past an entry point's or table's own size, so a
/// firmware's wrong pointer or size gives None (real machines boot this).
pub unsafe fn find_smbios_processor(system: *mut SystemTable, map: &[u8], descriptor_size: usize) -> Option<otw_vm::kernel::processor::FirmwareProcessor> {
    use otw_vm::kernel::processor::{covered_length, smbios_processor, smbios_table, SMBIOS_ENTRY_MAX};
    if descriptor_size < core::mem::size_of::<MemoryDescriptor>() {
        return None;
    }
    let ranges = map.chunks_exact(descriptor_size).map(|d| {
        let d = core::ptr::read_unaligned(d.as_ptr() as *const MemoryDescriptor);
        (d.physical_start, d.number_of_pages.saturating_mul(4096))
    });
    let count = (*system).number_of_table_entries;
    let table = (*system).configuration_table as *const u8;
    if table.is_null() {
        return None;
    }
    // The 3.0 entry point's table, else the 32-bit one's.
    let mut found: [Option<(u64, usize)>; 2] = [None, None];
    for i in 0..count {
        let entry = table.add(i * 24);
        let guid = core::slice::from_raw_parts(entry, 16);
        let which = if guid == SMBIOS3_GUID { 0 } else if guid == SMBIOS_GUID { 1 } else { continue };
        let pointer = core::ptr::read_unaligned(entry.add(16) as *const u64);
        if pointer == 0 || found[which].is_some() {
            continue;
        }
        let mut bytes = [0u8; SMBIOS_ENTRY_MAX];
        let n = covered_length(ranges.clone(), pointer, SMBIOS_ENTRY_MAX);
        core::ptr::copy_nonoverlapping(pointer as *const u8, bytes.as_mut_ptr(), n);
        found[which] = smbios_table(&bytes[..n]);
    }
    found.iter().flatten().find_map(|&(address, size)| {
        let n = covered_length(ranges.clone(), address, size);
        smbios_processor(core::slice::from_raw_parts(address as *const u8, n))
    })
}

/// The ACPI root pointer from the configuration table (2.0 preferred).
pub unsafe fn find_acpi(system: *mut SystemTable) -> u64 {
    let count = (*system).number_of_table_entries;
    let table = (*system).configuration_table as *const u8;
    let mut found = 0;
    for i in 0..count {
        // Each entry: a GUID (16 bytes) and a pointer.
        let entry = table.add(i * 24);
        let guid = core::slice::from_raw_parts(entry, 16);
        let pointer = core::ptr::read_unaligned(entry.add(16) as *const u64);
        if guid == ACPI_20_GUID {
            return pointer;
        }
        if guid == ACPI_10_GUID {
            found = pointer;
        }
    }
    found
}


/// Seconds since 1970-01-01 00:00:00 UTC from a UEFI civil timestamp.
pub fn efi_time_to_unix(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> u64 {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour >= 24 || minute >= 60 || second >= 60 {
        return 0;
    }
    // Days from a civil date (Howard Hinnant's algorithm).
    let year = year as i64;
    let month = month as i64;
    let day = day as i64;
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    if days < 0 {
        return 0;
    }
    (days * 86_400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64) as u64
}

/// Read the wall-clock time via RuntimeServices->GetTime before ExitBootServices.
pub unsafe fn boot_unix_time(system: *mut SystemTable) -> u64 {
    if system.is_null() {
        return 0;
    }
    let runtime = (*system).runtime_services;
    if runtime.is_null() {
        return 0;
    }
    let mut time = Time {
        year: 0,
        month: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        pad1: 0,
        nanosecond: 0,
        time_zone: 0,
        daylight: 0,
        pad2: 0,
    };
    if ((*runtime).get_time)(&mut time, core::ptr::null_mut()) != SUCCESS {
        return 0;
    }
    efi_time_to_unix(time.year, time.month, time.day, time.hour, time.minute, time.second)
}

/// Connect all PCI root bridge handles recursively so UEFI assigns PCIe BARs
/// and attaches drivers (including GOP on PCIe display adapters) before
/// ExitBootServices.
pub unsafe fn connect_pci_controllers(system: *mut SystemTable) {
    const BY_PROTOCOL: u32 = 2;
    if system.is_null() {
        return;
    }
    let boot = (*system).boot_services;
    if boot.is_null() {
        return;
    }
    let mut count = 0usize;
    let mut handles: *mut Handle = core::ptr::null_mut();
    let status = ((*boot).locate_handle_buffer)(
        BY_PROTOCOL,
        &PCI_ROOT_BRIDGE_IO_GUID,
        core::ptr::null_mut(),
        &mut count,
        &mut handles,
    );
    if status != SUCCESS || handles.is_null() {
        return;
    }
    for i in 0..count {
        let handle = *handles.add(i);
        let _ = ((*boot).connect_controller)(handle, core::ptr::null(), core::ptr::null(), true);
    }
    let _ = ((*boot).free_pool)(handles as *mut c_void);
}

/// The EDID protocols' interface (the UEFI specification's EDID Active and
/// EDID Discovered protocols, beside the Graphics Output Protocol): the
/// size and the bytes.
#[repr(C)]
struct EdidProtocol {
    size: u32,
    edid: *const u8,
}

/// The EDID of the display `gop` drives (#1764): the firmware's EDID
/// Active protocol on the GOP's handle (what it uses, after any override),
/// else its EDID Discovered one (what the display sent), copied into
/// `out` (the base block and the first extension): the bytes copied, 0
/// for none.
pub unsafe fn gop_edid(system: *mut SystemTable, gop: *mut c_void, out: &mut [u8; 256]) -> usize {
    const BY_PROTOCOL: u32 = 2;
    let boot = (*system).boot_services;
    let mut count = 0usize;
    let mut handles: *mut Handle = core::ptr::null_mut();
    if ((*boot).locate_handle_buffer)(BY_PROTOCOL, &GRAPHICS_OUTPUT_GUID, core::ptr::null_mut(), &mut count, &mut handles) != SUCCESS || handles.is_null() {
        return 0;
    }
    let mut copied = 0;
    for i in 0..count {
        let handle = *handles.add(i);
        let mut interface: *mut c_void = core::ptr::null_mut();
        if ((*boot).handle_protocol)(handle, &GRAPHICS_OUTPUT_GUID, &mut interface) != SUCCESS || interface != gop {
            continue;
        }
        for guid in [&EDID_ACTIVE_GUID, &EDID_DISCOVERED_GUID] {
            let mut edid: *mut c_void = core::ptr::null_mut();
            if ((*boot).handle_protocol)(handle, guid, &mut edid) != SUCCESS || edid.is_null() {
                continue;
            }
            let edid = &*(edid as *const EdidProtocol);
            if edid.size == 0 || edid.edid.is_null() {
                continue;
            }
            copied = (edid.size as usize).min(out.len());
            core::ptr::copy_nonoverlapping(edid.edid, out.as_mut_ptr(), copied);
            break;
        }
        break;
    }
    let _ = ((*boot).free_pool)(handles as *mut c_void);
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn uefi_table_and_time_layouts_match_spec() {
        assert_eq!(size_of::<Time>(), 16);
        assert_eq!(offset_of!(RuntimeServices, get_time), 24);
        // (UEFI 2.10, 4.5.1: GetVariable and SetVariable, #2274.)
        assert_eq!(offset_of!(RuntimeServices, get_variable), 72);
        assert_eq!(offset_of!(RuntimeServices, set_variable), 88);
        assert_eq!(offset_of!(BootServices, connect_controller), 264);
        assert_eq!(offset_of!(BootServices, locate_handle_buffer), 312);
        assert_eq!(offset_of!(BootServices, locate_protocol), 320);
    }

    #[test]
    fn efi_time_to_unix_converts_epoch_leap_years_and_modern_dates() {
        assert_eq!(efi_time_to_unix(1970, 1, 1, 0, 0, 0), 0);
        assert_eq!(efi_time_to_unix(1970, 1, 2, 1, 1, 1), 86_400 + 3600 + 60 + 1);
        assert_eq!(efi_time_to_unix(2000, 2, 29, 0, 0, 0), 951_782_400);
        assert_eq!(efi_time_to_unix(2000, 3, 1, 0, 0, 0), 951_868_800);
        // 2100 is a non-leap century year (2028..2100 rule).
        assert_eq!(
            efi_time_to_unix(2100, 3, 1, 0, 0, 0) - efi_time_to_unix(2100, 2, 28, 0, 0, 0),
            86_400
        );
        assert_eq!(efi_time_to_unix(2024, 2, 29, 12, 30, 45), 1_709_209_845);
        assert_eq!(efi_time_to_unix(2026, 12, 2, 17, 19, 58), 1_796_231_998);
    }

    #[test]
    fn efi_time_to_unix_rejects_pre_epoch_and_invalid_fields() {
        assert_eq!(efi_time_to_unix(1969, 12, 31, 23, 59, 59), 0);
        assert_eq!(efi_time_to_unix(2026, 0, 1, 0, 0, 0), 0);
        assert_eq!(efi_time_to_unix(2026, 13, 1, 0, 0, 0), 0);
        assert_eq!(efi_time_to_unix(2026, 1, 0, 0, 0, 0), 0);
        assert_eq!(efi_time_to_unix(2026, 1, 32, 0, 0, 0), 0);
        assert_eq!(efi_time_to_unix(2026, 1, 1, 24, 0, 0), 0);
        assert_eq!(efi_time_to_unix(2026, 1, 1, 0, 60, 0), 0);
        assert_eq!(efi_time_to_unix(2026, 1, 1, 0, 0, 60), 0);
    }

    #[test]
    fn connect_pci_controllers_and_boot_unix_time_drive_uefi_tables() {
        use core::sync::atomic::{AtomicUsize, Ordering};

        static LOCATED: AtomicUsize = AtomicUsize::new(0);
        static CONNECTED: AtomicUsize = AtomicUsize::new(0);
        static FREED: AtomicUsize = AtomicUsize::new(0);
        static mut HANDLES: [Handle; 2] = [0x1111 as Handle, 0x2222 as Handle];

        unsafe extern "efiapi" fn fake_get_time(time: *mut Time, caps: *mut c_void) -> Status {
            assert!(caps.is_null());
            (*time) = Time {
                year: 2026,
                month: 12,
                day: 2,
                hour: 17,
                minute: 19,
                second: 58,
                pad1: 0,
                nanosecond: 0,
                time_zone: 0,
                daylight: 0,
                pad2: 0,
            };
            SUCCESS
        }

        unsafe extern "efiapi" fn fake_locate_handle_buffer(
            search_type: u32,
            protocol: *const Guid,
            search_key: *mut c_void,
            no_handles: *mut usize,
            buffer: *mut *mut Handle,
        ) -> Status {
            assert_eq!(search_type, 2); // ByProtocol
            assert_eq!((*protocol).0, PCI_ROOT_BRIDGE_IO_GUID.0);
            assert_eq!((*protocol).1, PCI_ROOT_BRIDGE_IO_GUID.1);
            assert_eq!((*protocol).2, PCI_ROOT_BRIDGE_IO_GUID.2);
            assert_eq!((*protocol).3, PCI_ROOT_BRIDGE_IO_GUID.3);
            assert!(search_key.is_null());
            LOCATED.fetch_add(1, Ordering::SeqCst);
            *no_handles = 2;
            *buffer = core::ptr::addr_of_mut!(HANDLES) as *mut Handle;
            SUCCESS
        }

        unsafe extern "efiapi" fn fake_connect_controller(
            controller: Handle,
            driver: *const Handle,
            remaining: *const c_void,
            recursive: bool,
        ) -> Status {
            assert!(driver.is_null());
            assert!(remaining.is_null());
            assert!(recursive);
            assert!(controller == 0x1111 as Handle || controller == 0x2222 as Handle);
            CONNECTED.fetch_add(1, Ordering::SeqCst);
            SUCCESS
        }

        unsafe extern "efiapi" fn fake_free_pool(buffer: *mut c_void) -> Status {
            assert_eq!(buffer, core::ptr::addr_of_mut!(HANDLES) as *mut c_void);
            FREED.fetch_add(1, Ordering::SeqCst);
            SUCCESS
        }

        unsafe extern "efiapi" fn stub_memmap(_: *mut usize, _: *mut u8, _: *mut usize, _: *mut usize, _: *mut u32) -> Status { 1 }
        unsafe extern "efiapi" fn stub_alloc(_: u32, _: usize, _: *mut *mut c_void) -> Status { 1 }
        unsafe extern "efiapi" fn stub_handle(_: Handle, _: *const Guid, _: *mut *mut c_void) -> Status { 1 }
        unsafe extern "efiapi" fn stub_load(_: bool, _: Handle, _: *const u8, _: *const c_void, _: usize, _: *mut Handle) -> Status { 1 }
        unsafe extern "efiapi" fn stub_start(_: Handle, _: *mut usize, _: *mut *mut u16) -> Status { 1 }
        unsafe extern "efiapi" fn stub_ebs(_: Handle, _: usize) -> Status { 1 }
        unsafe extern "efiapi" fn stub_wd(_: usize, _: u64, _: usize, _: *const u16) -> Status { 1 }
        unsafe extern "efiapi" fn stub_loc(_: *const Guid, _: *mut c_void, _: *mut *mut c_void) -> Status { 1 }

        let hdr = TableHeader { signature: 0, revision: 0, header_size: 0, crc32: 0, reserved: 0 };
        let hdr2 = TableHeader { signature: 0, revision: 0, header_size: 0, crc32: 0, reserved: 0 };
        let hdr3 = TableHeader { signature: 0, revision: 0, header_size: 0, crc32: 0, reserved: 0 };

        unsafe extern "efiapi" fn stub_get_variable(_: *const u16, _: *const Guid, _: *mut u32, _: *mut usize, _: *mut c_void) -> Status { 1 }
        unsafe extern "efiapi" fn stub_set_variable(_: *const u16, _: *const Guid, _: u32, _: usize, _: *const c_void) -> Status { 1 }
        let mut runtime = RuntimeServices {
            header: hdr,
            get_time: fake_get_time,
            set_time: 0,
            get_wakeup_time: 0,
            set_wakeup_time: 0,
            set_virtual_address_map: 0,
            convert_pointer: 0,
            get_variable: stub_get_variable,
            get_next_variable_name: 0,
            set_variable: stub_set_variable,
        };
        let mut boot = BootServices {
            header: hdr2,
            raise_tpl: 0,
            restore_tpl: 0,
            allocate_pages: 0,
            free_pages: 0,
            get_memory_map: stub_memmap,
            allocate_pool: stub_alloc,
            free_pool: fake_free_pool,
            create_event: 0,
            set_timer: 0,
            wait_for_event: 0,
            signal_event: 0,
            close_event: 0,
            check_event: 0,
            install_protocol_interface: 0,
            reinstall_protocol_interface: 0,
            uninstall_protocol_interface: 0,
            handle_protocol: stub_handle,
            reserved: 0,
            register_protocol_notify: 0,
            locate_handle: 0,
            locate_device_path: 0,
            install_configuration_table: 0,
            load_image: stub_load,
            start_image: stub_start,
            exit: 0,
            unload_image: 0,
            exit_boot_services: stub_ebs,
            get_next_monotonic_count: 0,
            stall: 0,
            set_watchdog_timer: stub_wd,
            connect_controller: fake_connect_controller,
            disconnect_controller: 0,
            open_protocol: 0,
            close_protocol: 0,
            open_protocol_information: 0,
            protocols_per_handle: 0,
            locate_handle_buffer: fake_locate_handle_buffer,
            locate_protocol: stub_loc,
        };
        let mut system = SystemTable {
            header: hdr3,
            firmware_vendor: core::ptr::null(),
            firmware_revision: 0,
            console_in_handle: core::ptr::null_mut(),
            con_in: core::ptr::null_mut(),
            console_out_handle: core::ptr::null_mut(),
            con_out: core::ptr::null_mut(),
            standard_error_handle: core::ptr::null_mut(),
            std_err: core::ptr::null_mut(),
            runtime_services: &mut runtime,
            boot_services: &mut boot,
            number_of_table_entries: 0,
            configuration_table: core::ptr::null_mut(),
        };

        unsafe {
            assert_eq!(boot_unix_time(&mut system), 1_796_231_998);
            connect_pci_controllers(&mut system);
        }
        assert_eq!(LOCATED.load(Ordering::SeqCst), 1);
        assert_eq!(CONNECTED.load(Ordering::SeqCst), 2);
        assert_eq!(FREED.load(Ordering::SeqCst), 1);
    }
}
