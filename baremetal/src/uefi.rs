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
    pub runtime_services: *mut c_void,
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
    connect_controller: usize,
    disconnect_controller: usize,
    open_protocol: usize,
    close_protocol: usize,
    open_protocol_information: usize,
    protocols_per_handle: usize,
    locate_handle_buffer: usize,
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
/// (from its device's device path), if the firmware says.
pub unsafe fn boot_partition(image: Handle, system: *mut SystemTable) -> Option<[u8; 16]> {
    let boot = (*system).boot_services;
    let mut loaded: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(image, &LOADED_IMAGE_GUID, &mut loaded) != SUCCESS || loaded.is_null() {
        return None;
    }
    let device = (*(loaded as *mut LoadedImage)).device_handle;
    let mut path: *mut c_void = core::ptr::null_mut();
    if ((*boot).handle_protocol)(device, &DEVICE_PATH_GUID, &mut path) != SUCCESS || path.is_null() {
        return None;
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
    otw_vm::filesystem::device_path_partition(core::slice::from_raw_parts(start, length))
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
