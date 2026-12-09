//! The screen's modes. On QEMU's (and Bochs') standard VGA or `bochs-display`
//! the kernel changes the mode itself, at once: the Bochs VBE extensions
//! ("DISPI"), via MMIO BAR2 (`BAR2 + 0x500 + (reg << 1)`) when present or the
//! `x86_64` index/data ports (`0x1CE`/`0x1CF`), with the screen in the linear
//! framebuffer at BAR0 (where the firmware's mode is too). On any other card
//! the screen keeps the firmware's (UEFI GOP) mode; a mode chosen in Settings
//! is kept on the EFI system partition (`\EFI\OTW\DISPLAY.TXT`), which the
//! boot path reads before ExitBootServices to pick that GOP mode.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};

use otw_vm::win32::adapter::{self, Adapter, Mode, Takes};

use crate::sync::SpinLock;
use crate::{log, BootInfo};

#[cfg(target_arch = "x86_64")]
const INDEX: u16 = 0x01CE;
#[cfg(target_arch = "x86_64")]
const DATA: u16 = 0x01CF;
const MMIO_DISPI_OFFSET: u64 = 0x500;
const REG_ID: u16 = 0;
const REG_XRES: u16 = 1;
const REG_YRES: u16 = 2;
const REG_BPP: u16 = 3;
const REG_ENABLE: u16 = 4;
const REG_VIRT_WIDTH: u16 = 6;
const REG_X_OFFSET: u16 = 8;
const REG_Y_OFFSET: u16 = 9;
const REG_VIDEO_MEMORY_64K: u16 = 0xA;
const ENABLED: u16 = 0x01;
const LINEAR: u16 = 0x40;
/// The interface versions with a linear framebuffer (0xB0C2 on).
const IDS: core::ops::RangeInclusive<u16> = 0xB0C2..=0xB0C5;
/// The largest mode offered (the desktop keeps three copies of the screen).
const LARGEST: Mode = Mode::new(1920, 1200);
/// Where the mode chosen for the next start is kept, on the EFI system
/// partition (the boot path reads it there).
pub const SAVED_PATH: &str = "EFI/OTW/DISPLAY.TXT";

#[cfg(target_arch = "x86_64")]
fn outw(port: u16, value: u16) {
    unsafe { core::arch::asm!("out dx, ax", in("dx") port, in("ax") value, options(nomem, nostack)) };
}

#[cfg(target_arch = "x86_64")]
fn inw(port: u16) -> u16 {
    let value: u16;
    unsafe { core::arch::asm!("in ax, dx", out("ax") value, in("dx") port, options(nomem, nostack)) };
    value
}

#[derive(Clone, Copy)]
enum Dispi {
    Mmio(u64),
    #[cfg(target_arch = "x86_64")]
    Ports,
}

impl Dispi {
    fn probe(device: &crate::pci::Device) -> Option<Self> {
        device.enable();
        let (bar2_base, bar2_size) = device.bar(2);
        if bar2_base != 0 && bar2_size >= 0x1000 {
            return Some(Self::Mmio(crate::arch::map_device(bar2_base, 0x1000)));
        }
        #[cfg(target_arch = "x86_64")]
        {
            Some(Self::Ports)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            None
        }
    }

    fn read(self, register: u16) -> u16 {
        match self {
            Self::Mmio(mmio_base) => unsafe {
                read_volatile((mmio_base + MMIO_DISPI_OFFSET + (register as u64) * 2) as *const u16)
            },
            #[cfg(target_arch = "x86_64")]
            Self::Ports => {
                outw(INDEX, register);
                inw(DATA)
            }
        }
    }

    fn write(self, register: u16, value: u16) {
        match self {
            Self::Mmio(mmio_base) => unsafe {
                write_volatile((mmio_base + MMIO_DISPI_OFFSET + (register as u64) * 2) as *mut u16, value)
            },
            #[cfg(target_arch = "x86_64")]
            Self::Ports => {
                outw(INDEX, register);
                outw(DATA, value);
            }
        }
    }
}

/// What the screen is now: where its pixels are and how they lie.
#[derive(Clone, Copy)]
pub struct Screen {
    pub framebuffer: *mut u32,
    pub width: usize,
    pub height: usize,
    pub stride: usize,
    pub bgr: bool,
}

unsafe impl Send for Screen {}

impl Screen {
    pub fn of(info: &BootInfo) -> Self {
        Self { framebuffer: info.framebuffer, width: info.width, height: info.height, stride: info.stride, bgr: info.bgr }
    }
}

static SCREEN: SpinLock<Option<Screen>> = SpinLock::new(None);
/// The EFI system partition, where the mode for the next start is kept.
static ESP: SpinLock<Option<otw_vm::fat32::Fat32FileSystem>> = SpinLock::new(None);

/// The screen as it is now.
pub fn screen() -> Option<Screen> {
    *SCREEN.lock()
}

/// The screen as it is now, without waiting for the lock (for the stop
/// screen: `None` while someone holds it).
pub fn try_screen() -> Option<Screen> {
    SCREEN.try_lock().and_then(|screen| *screen)
}

/// Keep the EFI system partition, for saving the mode.
pub fn set_esp(fs: otw_vm::fat32::Fat32FileSystem) {
    *ESP.lock() = Some(fs);
}

/// The EFI system partition the kernel was loaded from, if found.
pub fn esp() -> Option<otw_vm::fat32::Fat32FileSystem> {
    ESP.lock().clone()
}

fn read_saved() -> Option<Mode> {
    let esp = ESP.lock();
    let text = esp.as_ref()?.read_file(SAVED_PATH).ok()?;
    Mode::parse(core::str::from_utf8(&text).ok()?)
}

fn write_saved(mode: Option<Mode>) -> Result<(), String> {
    let esp = ESP.lock();
    let fs = esp.as_ref().ok_or_else(|| String::from("The EFI system partition was not found: the mode cannot be kept."))?;
    let text = mode.map(Mode::text).unwrap_or_default();
    let _ = fs.create_dir("EFI/OTW");
    fs.write_file(SAVED_PATH, text.as_bytes()).map_err(|e| format!("The mode could not be kept: {e:?}"))
}

/// QEMU's standard VGA or `bochs-display`: modes change at once.
struct Bochs {
    dispi: Dispi,
    /// Where the framebuffer is mapped.
    virtual_base: u64,
    memory: u64,
    modes: Vec<Mode>,
}

impl Bochs {
    fn current_mode(&self) -> Mode {
        Mode::new(self.dispi.read(REG_XRES) as u32, self.dispi.read(REG_YRES) as u32)
    }

    fn set(&self, mode: Mode) {
        let virt_width = adapter::aligned_stride(mode, self.memory) as u16;
        self.dispi.write(REG_ENABLE, 0);
        self.dispi.write(REG_XRES, mode.width as u16);
        self.dispi.write(REG_YRES, mode.height as u16);
        self.dispi.write(REG_BPP, 32);
        // Set VIRT_WIDTH before ENABLE so bochs-display never sees an
        // unaligned framebuffer size (Apple Silicon HVF requires 16 KiB
        // alignment), and again after ENABLE because standard VGA resets
        // VIRT_WIDTH when enabled.
        self.dispi.write(REG_VIRT_WIDTH, virt_width);
        self.dispi.write(REG_ENABLE, ENABLED | LINEAR);
        self.dispi.write(REG_VIRT_WIDTH, virt_width);
        self.dispi.write(REG_X_OFFSET, 0);
        self.dispi.write(REG_Y_OFFSET, 0);
        let stride = (self.dispi.read(REG_VIRT_WIDTH) as usize).max(mode.width as usize);
        *SCREEN.lock() = Some(Screen { framebuffer: self.virtual_base as *mut u32, width: mode.width as usize, height: mode.height as usize, stride, bgr: true });
        log!("OTW kernel: screen now {}x{} (stride {stride})", mode.width, mode.height);
    }
}

impl Adapter for Bochs {
    fn name(&self) -> String {
        format!("QEMU standard VGA ({} MiB)", self.memory >> 20)
    }
    fn modes(&self) -> Vec<Mode> {
        self.modes.clone()
    }
    fn current(&self) -> Mode {
        self.current_mode()
    }
    fn takes(&self) -> Takes {
        Takes::Now
    }
    fn switch(&mut self, mode: Mode) -> Result<(), String> {
        if !self.modes.contains(&mode) {
            return Err(format!("The adapter cannot show {}.", mode.label()));
        }
        self.set(mode);
        Ok(())
    }
    fn saved(&self) -> Option<Mode> {
        read_saved()
    }
    fn save(&mut self, mode: Option<Mode>) -> Result<(), String> {
        write_saved(mode)
    }
}

/// Any other card: the firmware's modes, for the next start.
struct Firmware {
    modes: Vec<Mode>,
    current: Mode,
}

impl Adapter for Firmware {
    fn name(&self) -> String {
        String::from("UEFI graphics output")
    }
    fn modes(&self) -> Vec<Mode> {
        self.modes.clone()
    }
    fn current(&self) -> Mode {
        self.current
    }
    fn takes(&self) -> Takes {
        Takes::NextStart
    }
    fn switch(&mut self, _mode: Mode) -> Result<(), String> {
        Err(String::from("This display changes mode when the computer next starts."))
    }
    fn saved(&self) -> Option<Mode> {
        read_saved()
    }
    fn save(&mut self, mode: Option<Mode>) -> Result<(), String> {
        write_saved(mode)
    }
}

/// Find out what drives the screen and give the library its adapter: the
/// standard VGA's own (and, there, the mode kept for this start if the
/// firmware could not show it), else the firmware's modes.
pub fn init(info: &BootInfo, devices: &[crate::pci::Device]) {
    *SCREEN.lock() = Some(Screen::of(info));
    let current = Mode::new(info.width as u32, info.height as u32);
    let vga = devices.iter().find(|d| (d.vendor, d.device) == (0x1234, 0x1111) && d.class == 0x03);
    if let Some((device, dispi)) = vga.and_then(|d| Dispi::probe(d).map(|dispi| (d, dispi))) {
        let id = dispi.read(REG_ID);
        let (physical, size) = device.bar(0);
        if IDS.contains(&id) && physical != 0 && size != 0 {
            let reported = dispi.read(REG_VIDEO_MEMORY_64K) as u64 * 64 * 1024;
            let memory = if reported == 0 { size } else { reported.min(size) };
            // The whole framebuffer, for every mode it holds.
            let virtual_base = crate::paging::map_framebuffer(physical, memory);
            let shown = (current.width > 0 && current.height > 0).then_some(current);
            let modes = adapter::fitting(LARGEST, memory, shown);
            log!("OTW kernel: display: Bochs VBE {id:#x}, {} MiB at {physical:#x}, {} modes", memory >> 20, modes.len());
            // The firmware's framebuffer is the start of the same memory.
            *SCREEN.lock() = Some(Screen { framebuffer: virtual_base as *mut u32, ..Screen::of(info) });
            let bochs = Bochs { dispi, virtual_base, memory, modes };
            // A mode kept for the next start, or, when the firmware left the
            // screen off (no GOP driver, as with QEMU's bochs-display on
            // ARM64), the largest mode the card can show.
            if let Some(mode) = adapter::opening_mode(current, &bochs.modes, read_saved()) {
                bochs.set(mode);
            }
            adapter::install(Box::new(bochs));
            return;
        }
    }
    let mut modes: Vec<Mode> = info.modes[..info.mode_count].iter().map(|&(w, h)| Mode::new(w as u32, h as u32)).collect();
    if !modes.contains(&current) {
        modes.push(current);
    }
    modes.sort_by_key(|m| (m.width as u64 * m.height as u64, m.width));
    modes.dedup();
    if current.width == 0 || current.height == 0 || info.framebuffer.is_null() {
        crate::fatal("no graphics output");
    }
    log!("OTW kernel: display: the firmware's {} modes (changes at the next start)", modes.len());
    adapter::install(Box::new(Firmware { modes, current }));
}
