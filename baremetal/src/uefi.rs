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
    allocate_pool: usize,
    free_pool: usize,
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
    load_image: usize,
    start_image: usize,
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
/// from.
#[repr(C)]
pub struct LoadedImage {
    pub revision: u32,
    pub parent_handle: Handle,
    pub system_table: *mut SystemTable,
    pub device_handle: Handle,
}

#[repr(C)]
pub struct SimpleFileSystem {
    pub revision: u64,
    pub open_volume: unsafe extern "efiapi" fn(*mut SimpleFileSystem, *mut *mut File) -> Status,
}

/// EFI_FILE_PROTOCOL, as far as reading.
#[repr(C)]
pub struct File {
    pub revision: u64,
    pub open: unsafe extern "efiapi" fn(*mut File, *mut *mut File, *const u16, u64, u64) -> Status,
    pub close: unsafe extern "efiapi" fn(*mut File) -> Status,
    delete: usize,
    pub read: unsafe extern "efiapi" fn(*mut File, *mut usize, *mut c_void) -> Status,
}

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

/// Read the start of file `path` (`\EFI\...`) into `buffer` from the
/// partition the kernel was loaded from; how many bytes, or None.
pub unsafe fn read_boot_file(image: Handle, system: *mut SystemTable, path: &str, buffer: &mut [u8]) -> Option<usize> {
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
    let mut name = [0u16; 64];
    for (slot, unit) in name.iter_mut().take(63).zip(path.encode_utf16()) {
        *slot = unit;
    }
    let mut file: *mut File = core::ptr::null_mut();
    let opened = ((*root).open)(root, &mut file, name.as_ptr(), 1, 0);
    let mut read = None;
    if opened == SUCCESS && !file.is_null() {
        let mut size = buffer.len();
        if ((*file).read)(file, &mut size, buffer.as_mut_ptr() as *mut c_void) == SUCCESS {
            read = Some(size.min(buffer.len()));
        }
        ((*file).close)(file);
    }
    ((*root).close)(root);
    read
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
