//! AArch64 platform I/O: PL011 / SBSA MMIO UART (discovered from ACPI SPCR,
//! preceded by a 16 KiB lock-protected early ring buffer), no-op PS/2 stubs
//! (ARM64 input uses USB HID), and wall-clock time anchored at UEFI boot time
//! plus the Generic Virtual Timer uptime and a software offset.

use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};

#[allow(unused_imports)]
pub use crate::console::{log_line, Input};
use crate::sync::SpinLock;

// ── PL011 / SBSA UART & pre-SPCR early log buffer ──

const EARLY_CAP: usize = 16 * 1024;
const UARTDR: u64 = 0x00;
const UARTFR: u64 = 0x18;
const TXFF: u32 = 1 << 5;

struct EarlyBuf {
    start: usize,
    len: usize,
    bytes: [u8; EARLY_CAP],
}

impl EarlyBuf {
    const fn new() -> Self {
        Self { start: 0, len: 0, bytes: [0; EARLY_CAP] }
    }

    fn push_bytes(&mut self, data: &[u8]) {
        for &b in data {
            if self.len < EARLY_CAP {
                let idx = (self.start + self.len) % EARLY_CAP;
                self.bytes[idx] = b;
                self.len += 1;
            } else {
                self.bytes[self.start] = b;
                self.start = (self.start + 1) % EARLY_CAP;
            }
        }
    }

    fn drain_with(&mut self, mut emit: impl FnMut(u8)) {
        for i in 0..self.len {
            emit(self.bytes[(self.start + i) % EARLY_CAP]);
        }
        self.start = 0;
        self.len = 0;
    }
}

static EARLY_BUF: SpinLock<EarlyBuf> = SpinLock::new(EarlyBuf::new());
static UART_BASE: AtomicU64 = AtomicU64::new(0);

pub fn serial_init() {}

fn pl011_putc(base: u64, byte: u8) {
    unsafe {
        let mut spins = 0u32;
        while (core::ptr::read_volatile((base + UARTFR) as *const u32) & TXFF) != 0
            && spins < 1_000_000
        {
            spins += 1;
            core::hint::spin_loop();
        }
        core::ptr::write_volatile((base + UARTDR) as *mut u32, byte as u32);
    }
}

fn pl011_write_text_byte(base: u64, byte: u8) {
    if byte == b'\n' {
        pl011_putc(base, b'\r');
    }
    pl011_putc(base, byte);
}

/// Map the ACPI SPCR UART (PL011 / SBSA), flush any bytes buffered earlier in
/// boot, and switch `serial_write_str` to write straight to MMIO.
pub fn init_spcr(port: Option<crate::acpi_tables::SerialPort>) {
    let Some(port) = port else {
        return;
    };
    if port.base == 0 {
        return;
    }
    let base = crate::arch::map_device(port.base, 0x1000);
    {
        let mut early = EARLY_BUF.lock();
        early.drain_with(|b| pl011_write_text_byte(base, b));
        UART_BASE.store(base, Ordering::Release);
    }
    crate::log!("OTW kernel: SPCR {:?} UART at {:#x}", port.kind, port.base);
}

pub fn serial_write_str(s: &str) {
    let base = UART_BASE.load(Ordering::Acquire);
    if base != 0 {
        for byte in s.bytes() {
            pl011_write_text_byte(base, byte);
        }
        return;
    }
    if let Some(mut early) = EARLY_BUF.try_lock() {
        let base = UART_BASE.load(Ordering::Acquire);
        if base != 0 {
            drop(early);
            for byte in s.bytes() {
                pl011_write_text_byte(base, byte);
            }
        } else {
            early.push_bytes(s.as_bytes());
        }
    }
}

// ── PS/2 stubs (ARM64 platforms have no 8042 PS/2 controller) ──

pub fn ps2_init() -> bool {
    false
}

pub fn ps2_route_interrupts(_machine: &crate::acpi::Machine) {}

pub fn ps2_poll() -> Option<Input> {
    None
}

pub fn ps2_set_lights(_lights: u8) {}

pub fn ps2_mouse_wheel() -> bool {
    false
}

// ── Wall-clock time (UEFI GetTime at boot + uptime + software offset) ──

static RTC_OFFSET_SECS: AtomicI64 = AtomicI64::new(0);

const fn compute_unix_time(boot_unix: u64, uptime_us: u64, offset_secs: i64) -> u64 {
    let base = boot_unix.saturating_add(uptime_us / 1_000_000);
    if offset_secs >= 0 {
        base.saturating_add(offset_secs as u64)
    } else {
        base.saturating_sub(offset_secs.unsigned_abs())
    }
}

const fn compute_offset_secs(target_unix: u64, boot_unix: u64, uptime_us: u64) -> i64 {
    let base = boot_unix.saturating_add(uptime_us / 1_000_000);
    if target_unix >= base {
        let diff = target_unix - base;
        if diff > i64::MAX as u64 {
            i64::MAX
        } else {
            diff as i64
        }
    } else {
        let diff = base - target_unix;
        if diff > i64::MAX as u64 {
            i64::MIN
        } else {
            -(diff as i64)
        }
    }
}

const fn unix_to_hms(unix: u64) -> (u8, u8, u8) {
    let of_day = unix % 86_400;
    (
        (of_day / 3600) as u8,
        ((of_day % 3600) / 60) as u8,
        (of_day % 60) as u8,
    )
}

/// Seconds since 1970 (UTC) from UEFI boot time, monotonic uptime, and any
/// adjustment set via `rtc_set_unix_time`.
pub fn rtc_unix_time() -> u64 {
    compute_unix_time(
        crate::boot_unix_time(),
        crate::apic::now_us(),
        RTC_OFFSET_SECS.load(Ordering::Relaxed),
    )
}

/// Time of day `(hours, minutes, seconds)` in UTC.
#[allow(dead_code)]
pub fn rtc_time() -> (u8, u8, u8) {
    unix_to_hms(rtc_unix_time())
}

/// Adjust the kernel's wall-clock offset so `rtc_unix_time()` reads `unix`.
pub fn rtc_set_unix_time(unix: u64) {
    let offset = compute_offset_secs(unix, crate::boot_unix_time(), crate::apic::now_us());
    RTC_OFFSET_SECS.store(offset, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtc_offset_and_hms_round_trip() {
        let boot = 1_700_000_000u64;
        let up_us = 42_500_000u64; // 42s
        assert_eq!(compute_unix_time(boot, up_us, 0), 1_700_000_042);

        // Move clock forward and backward.
        let fwd = compute_offset_secs(1_700_003_600, boot, up_us);
        assert_eq!(compute_unix_time(boot, up_us + 10_000_000, fwd), 1_700_003_610);

        let back = compute_offset_secs(1_699_999_000, boot, up_us);
        assert_eq!(compute_unix_time(boot, up_us, back), 1_699_999_000);

        // 1970-01-01 13:45:09 UTC -> 13*3600 + 45*60 + 9 = 49_509.
        assert_eq!(unix_to_hms(86_400 * 10 + 49_509), (13, 45, 9));
        assert_eq!(unix_to_hms(0), (0, 0, 0));
        assert_eq!(unix_to_hms(86_399), (23, 59, 59));
    }

    #[test]
    fn early_ring_buffer_wraps_cleanly_at_capacity() {
        let mut buf = EarlyBuf::new();
        buf.push_bytes(b"hello ");
        buf.push_bytes(b"world");
        let mut out = alloc::vec::Vec::new();
        buf.drain_with(|b| out.push(b));
        assert_eq!(out, b"hello world");
        assert_eq!(buf.len, 0);

        let pattern: alloc::vec::Vec<u8> = (0..(EARLY_CAP + 37)).map(|i| (i & 0xFF) as u8).collect();
        buf.push_bytes(&pattern);
        assert_eq!(buf.len, EARLY_CAP);
        out.clear();
        buf.drain_with(|b| out.push(b));
        assert_eq!(&out[..], &pattern[37..]);
    }
}
