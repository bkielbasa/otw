//! When the kernel stops (#28): the crash screen, with the reason, the
//! CPU, the registers, the stack named from the kernel's symbol file and
//! the last lines of the log; and the report kept on the EFI system
//! partition for the next start (the formats and the walk are
//! `otw_vm::kernel::crash`, tested there).
//!
//! At start ([`after_disks`]): last time's report, if the kernel stopped,
//! is copied to `EFI\OTW\CRASH.TXT` and offered on the desktop; the
//! report's file `EFI\OTW\CRASH.BIN` is made ready at its full size and
//! its sectors noted; this build's symbols are read
//! (`EFI\OTW\KERNEL.SYM`, or an update's `STAGED.SYM`/`PREVIOUS.SYM`).
//! When it stops ([`stop`]): the other CPUs are halted, the report
//! written into those sectors with the disk driver alone (no file system,
//! no lock waited for; a USB disk's controller driven by the stopping CPU
//! when its task is between rounds, #1188), and drawn.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use otw_vm::kernel::crash::unwind::{self, Image, Peek};
use otw_vm::kernel::crash::qr::{Ecc, QrCode};
use otw_vm::kernel::crash::short::Short;
use otw_vm::kernel::crash::{self, saved, LogRing, Report, Symbols};

use crate::disk::Disk;
use crate::log;
use crate::sync::SpinLock;

/// The log's last 16 KiB, written under the log's own turn-taking
/// (`console::log_line`).
static mut RING: LogRing<16384> = LogRing::new();

/// The log wrote `bytes` (the log's turn held).
pub fn logged(bytes: &[u8]) {
    // SAFETY: one writer at a time (the log's turn); a reader only reads
    // when the kernel stops.
    unsafe { (*core::ptr::addr_of_mut!(RING)).push(bytes) }
}

/// This build's function names, once read.
static SYMBOLS: SpinLock<Option<Symbols>> = SpinLock::new(None);
/// The disk and first sector of the EFI system partition the kernel came
/// from.
static ESP_PARTITION: SpinLock<Option<(Arc<dyn Disk>, u64)>> = SpinLock::new(None);
/// Where the report goes: the disk, and the sectors of `CRASH.BIN`.
static PLACE: SpinLock<Option<(Arc<dyn Disk>, Vec<u64>)>> = SpinLock::new(None);
/// The boot partition is on a USB disk whose controller the stopping CPU
/// cannot drive (`Disk::writes_when_stopped`): the crash screen says so.
static ON_USB: AtomicBool = AtomicBool::new(false);
/// The CPU that is stopping the kernel (+1; 0: none yet).
static STOPPING: AtomicUsize = AtomicUsize::new(0);
/// Set once the kernel stops: the other CPUs halt at their next interrupt.
pub static STOPPED: AtomicBool = AtomicBool::new(false);

/// The report as the kernel writes it when it stops (no allocation for
/// the file's bytes then).
static mut FILE: [u8; saved::SIZE] = [0; saved::SIZE];

/// The EFI system partition the kernel came from was found.
pub fn esp_found(disk: &Arc<dyn Disk>, first_lba: u64) {
    *ESP_PARTITION.lock() = Some((disk.clone(), first_lba));
}

extern "C" {
    static __ImageBase: u8;
}

/// The kernel's image in memory.
fn image() -> Option<Image> {
    let base = core::ptr::addr_of!(__ImageBase) as u64;
    // The headers only, until the image's size is known.
    Image::from_headers(&Ranges(vec![(base, base + 4096)]), base)
}

/// Memory the walk may read: the image and the stack.
struct Ranges(Vec<(u64, u64)>);

impl Peek for Ranges {
    fn peek(&self, at: u64, out: &mut [u8]) -> bool {
        let end = at.saturating_add(out.len() as u64);
        if !self.0.iter().any(|&(low, high)| at >= low && end <= high) {
            return false;
        }
        // SAFETY: inside the image or the running task's stack.
        unsafe { core::ptr::copy_nonoverlapping(at as *const u8, out.as_mut_ptr(), out.len()) };
        true
    }
}

/// Start: last time's report, the file for the next one, the symbols.
/// Returns whether the kernel stopped last time (its report is new).
pub fn after_disks() -> bool {
    let Some(esp) = crate::vga::esp() else {
        log!("OTW kernel: no boot partition: a crash report cannot be kept");
        return false;
    };
    load_symbols(&esp);
    let _ = esp.create_dir("EFI/OTW");
    let previous = esp.read_file(saved::BIN_PATH).ok();
    let mut found = false;
    if let Some(report) = previous.as_deref().and_then(saved::decode).filter(|r| r.state == saved::NEW) {
        let first = report.text.lines().find(|l| l.starts_with("Reason: ")).unwrap_or("").trim_start_matches("Reason: ");
        log!("OTW kernel: OTW stopped the last time it ran: {first}");
        match esp.write_file(saved::TEXT_PATH, report.text.as_bytes()) {
            Ok(()) => log!("OTW kernel: its report is EFI\\OTW\\CRASH.TXT on the boot partition"),
            Err(e) => log!("OTW kernel: its report could not be copied to CRASH.TXT: {e:?}"),
        }
        crate::desktop::crash_report_found(&report.text);
        found = true;
        // Shown: not offered again.
        let mut file = vec![0u8; saved::SIZE];
        saved::encode(&report.text, saved::SHOWN, &mut file);
        let _ = esp.write_file(saved::BIN_PATH, &file);
    } else if previous.as_ref().is_none_or(|f| f.len() != saved::SIZE) {
        if let Err(e) = esp.write_file(saved::BIN_PATH, &vec![0u8; saved::SIZE]) {
            log!("OTW kernel: the crash report's file cannot be made: {e:?}");
            return found;
        }
    }
    let Some((disk, first_lba)) = ESP_PARTITION.lock().clone() else { return found };
    if !disk.writes_when_stopped() {
        // A USB disk whose controller the stopping CPU cannot drive (#1180).
        log!("OTW kernel: started from {}: a crash report is shown and logged, but cannot be saved to it", disk.name());
        ON_USB.store(true, Ordering::SeqCst);
        return found;
    }
    let sectors = esp
        .file_extents(saved::BIN_PATH)
        .ok()
        .and_then(|extents| saved::extents_to_sectors(&extents, first_lba, disk.sector_size() as u64));
    match sectors {
        Some(sectors) if sectors.len() * disk.sector_size() >= saved::SIZE => {
            // What was written reaches the disk before anything relies on it.
            let _ = disk.flush();
            *PLACE.lock() = Some((disk, sectors));
        }
        _ => log!("OTW kernel: the crash report's file is not where it can be written"),
    }
    found
}

/// This build's symbols: `EFI\OTW\KERNEL.SYM`, or after an update the
/// staged or previous kernel's file (`STAGED.SYM`, `PREVIOUS.SYM`), the
/// one whose timestamp is this image's.
fn load_symbols(esp: &otw_vm::fat32::Fat32FileSystem) {
    let Some(image) = image() else { return };
    let mut found = 0;
    let files = otw_vm::update::boot::SYMBOL_FILES.iter().filter_map(|path| esp.read_file(path).ok()).inspect(|_| found += 1);
    let Some(symbols) = Symbols::own(image.timestamp, files) else {
        match found {
            0 => log!("OTW kernel: no symbol file: the crash screen gives addresses only"),
            _ => log!("OTW kernel: the symbol files are other builds' (this is {:08x}): not used", image.timestamp),
        }
        return;
    };
    log!("OTW kernel: {} function names for the crash screen", symbols.entries.len());
    *SYMBOLS.lock() = Some(symbols);
}

/// The registers where the kernel stopped.
pub enum Where {
    /// A panic (or a stop the kernel decided on): from here.
    Here,
    /// A CPU exception's frame (x86_64): RAX..R15 by number, RIP, RFLAGS,
    /// CR2, the error code.
    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    X64 { gpr: [u64; 16], rip: u64, rflags: u64, cr2: u64, error: u64 },
    /// A CPU exception's frame (ARM64): X0..X30, SP, ELR, ESR, FAR.
    #[cfg_attr(target_arch = "x86_64", allow(dead_code))]
    Arm64 { x: [u64; 31], sp: u64, elr: u64, esr: u64, far: u64 },
}

/// The stack from `at`, innermost first, and the registers to show.
#[inline(never)]
fn walk(image: &Image, at: &Where) -> (Vec<u64>, Vec<(&'static str, u64)>) {
    let stack_top = |sp: u64| crate::sched::current_stack().map(|(_, high)| high).filter(|&high| high > sp).unwrap_or(sp + 64 * 1024);
    let memory = |sp: u64| Ranges(vec![(image.base, image.base + image.size), (sp, stack_top(sp))]);
    match *at {
        #[cfg(target_arch = "x86_64")]
        Where::Here => {
            let (rip, rsp, rbp): (u64, u64, u64);
            unsafe { core::arch::asm!("lea {}, [rip]", "mov {}, rsp", "mov {}, rbp", out(reg) rip, out(reg) rsp, out(reg) rbp) };
            let mut regs = unwind::Regs64 { rip, ..Default::default() };
            regs.gpr[4] = rsp;
            regs.gpr[5] = rbp;
            (unwind::walk_x64(&memory(rsp), image, regs, 48), Vec::new())
        }
        #[cfg(target_arch = "aarch64")]
        Where::Here => {
            let (pc, sp, fp, lr): (u64, u64, u64, u64);
            unsafe { core::arch::asm!("adr {}, .", "mov {}, sp", "mov {}, x29", "mov {}, x30", out(reg) pc, out(reg) sp, out(reg) fp, out(reg) lr) };
            (unwind::walk_frame_records(&memory(sp), image, pc, lr, fp, false, 48), Vec::new())
        }
        Where::X64 { gpr, rip, rflags, cr2, error } => {
            let regs = unwind::Regs64 { gpr, rip };
            let frames = unwind::walk_x64(&memory(gpr[4]), image, regs, 48);
            (frames, otw_vm::kernel::crash::x64_registers(&gpr, rip, rflags, cr2, error))
        }
        Where::Arm64 { x, sp, elr, esr, far } => {
            // The link register is live when the stop came in a function
            // that had not saved it yet: shown either way.
            let frames = unwind::walk_frame_records(&memory(sp), image, elr, x[30], x[29], true, 48);
            const NAMES: [&str; 31] = [
                "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17", "x18", "x19", "x20", "x21",
                "x22", "x23", "x24", "x25", "x26", "x27", "x28", "fp", "lr",
            ];
            let mut registers = vec![("pc", elr), ("sp", sp), ("esr", esr), ("far", far)];
            registers.extend(NAMES.iter().zip(x.iter()).map(|(&n, &v)| (n, v)));
            (frames, registers)
        }
    }
}

/// The kernel stops: halt the other CPUs, write the report, draw the
/// crash screen. Returns whether it did (false: a stop while stopping,
/// which shows only `reason` on the plain stop screen).
pub fn stop(reason: &str, at: Where, last_line: &str) -> bool {
    let me = crate::apic::cpu_index();
    if STOPPING.compare_exchange(0, me + 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        // A second stop: on this CPU while reporting, or another CPU at
        // the same time (which halts: the first one reports).
        if STOPPING.load(Ordering::SeqCst) != me + 1 {
            crate::arch::halt_forever();
        }
        return false;
    }
    STOPPED.store(true, Ordering::SeqCst);
    for index in (0..crate::apic::cpu_count()).filter(|&i| i != me) {
        crate::apic::wake_cpu(index);
    }
    let image = image();
    let (frames, registers) = image.as_ref().map(|image| walk(image, &at)).unwrap_or_default();
    let symbols = SYMBOLS.try_lock();
    let build = image.as_ref().map_or(0, |i| i.timestamp);
    let base = image.map_or(0, |i| i.base);
    let report = Report {
        reason: String::from(reason),
        cpu: me,
        version: String::from(otw_vm::update::VERSION),
        uptime_ms: crate::apic::now_us() / 1000,
        registers,
        frames: Report::name_frames(&frames, base, symbols.as_ref().and_then(|s| s.as_ref())),
        image_base: base,
        // SAFETY: the other CPUs are halting; a line torn at the end does
        // no harm.
        log: unsafe { (*core::ptr::addr_of!(RING)).tail(40) },
    };
    drop(symbols);
    // The short form, for the QR code and the line under it (#485).
    let arch = if cfg!(target_arch = "aarch64") { "a64" } else { "x64" };
    let short = Short::of(&report, build, arch).text();
    let mut text = report.text();
    text.push_str("\nTo report it, send this line (otw-disk crash-stack names its frames):\n  ");
    text.push_str(&short);
    text.push('\n');
    for line in text.lines() {
        log!("{line}");
    }
    let saved = save(&text);
    let footer = vec![
        match saved {
            Ok(disk) => alloc::format!("This report was saved on the boot partition of {disk} (EFI\\OTW\\CRASH.TXT): OTW shows it at the next start."),
            Err(_) if ON_USB.load(Ordering::SeqCst) => {
                String::from("This report was not saved: OTW runs from a USB disk its controller cannot write to once it has stopped. It is in the log (serial port) only.")
            }
            Err(why) => alloc::format!("This report could not be saved ({why}): it is in the log (serial port) only."),
        },
        String::from(last_line),
    ];
    draw(&report, &footer, &short);
    true
}

/// Write the report into CRASH.BIN's sectors, with the disk driver alone
/// (a USB disk's: its controller driven by this CPU, #1188). The disk's
/// name, or why not.
fn save(text: &str) -> Result<String, &'static str> {
    let Some(place) = PLACE.try_lock() else { return Err("its place is in use") };
    let Some((disk, sectors)) = place.as_ref() else { return Err("no place for it") };
    // SAFETY: only the CPU stopping the kernel gets here, once.
    let file = unsafe { &mut *core::ptr::addr_of_mut!(FILE) };
    let used = saved::encode(text, saved::NEW, file);
    let size = disk.sector_size();
    let needed = used.div_ceil(size).min(sectors.len());
    let mut done = 0;
    for (first, count) in saved::runs(&sectors[..needed]) {
        let bytes = count * size;
        if let Err(why) = disk.write_stopped(first, &file[done..done + bytes]) {
            log!("OTW kernel: the crash report could not be written to {}: {why}", disk.name());
            return Err(why);
        }
        done += bytes;
    }
    disk.flush_stopped()?;
    log!("OTW kernel: the crash report was written to {}", disk.name());
    Ok(disk.name())
}

fn draw(report: &Report, footer: &[String], short: &str) {
    let info = crate::BOOT_INFO.load(Ordering::SeqCst);
    if info.is_null() {
        return;
    }
    let mut now = unsafe { *info };
    if let Some(screen) = crate::vga::try_screen() {
        now.framebuffer = screen.framebuffer;
        now.width = screen.width;
        now.height = screen.height;
        now.stride = screen.stride;
        now.bgr = screen.bgr;
    }
    let (scale, columns, rows) = crate::screen::crash_layout(now.width, now.height);
    // The QR code top right, the text beside it, the short form above
    // the footer (#485).
    let code = QrCode::encode(short.as_bytes(), Ecc::Medium);
    let place = code.as_ref().and_then(|code| crash::qr_place(now.width, now.height, scale, crate::screen::MARGIN, code.size));
    let mut below = crash::short_lines(short, columns);
    below.extend(footer.iter().cloned());
    let lines = report.screen_lines_beside(columns, rows, &below, place.map_or(0, |p| p.columns));
    unsafe { crate::screen::crash_screen(&now, &lines, scale) };
    if let (Some(code), Some(place)) = (code, place) {
        unsafe { crate::screen::crash_qr(&now, &code, &place) };
    }
}

/// Stop the kernel on purpose (a kernel built with `OTW_TEST_PANIC`):
/// `fault`, a CPU exception (a read from an address nothing is at);
/// anything else, a panic.
#[inline(never)]
pub fn force(how: &str) -> ! {
    if how == "fault" {
        log!("OTW kernel: OTW_TEST_PANIC: a read from an address nothing is at");
        // Not canonical on x86_64 (a general protection fault); not mapped
        // on ARM64.
        let nowhere = core::hint::black_box(0xDEAD_0000_0000_0000u64 as *const u64);
        let value = unsafe { core::ptr::read_volatile(nowhere) };
        panic!("read {value:#x} from nowhere");
    }
    panic!("forced by OTW_TEST_PANIC")
}
