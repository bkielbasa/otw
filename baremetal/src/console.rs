//! Shared kernel console log serialization and input events.

use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering};

static LOG_BUSY: AtomicBool = AtomicBool::new(false);

struct Writer;

impl fmt::Write for Writer {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        crate::io::serial_write_str(s);
        // Kept for the crash screen and report (#28).
        crate::crash::logged(s.as_bytes());
        // And for the test bridge, while it is on (#1787).
        crate::bridge::logged(s.as_bytes());
        Ok(())
    }
}

/// Write a line to the log, whole (CPUs take turns; one that waits long,
/// as an interrupt handler on the CPU writing would, goes ahead).
pub fn log_line(args: fmt::Arguments<'_>) {
    let mut spins = 0u32;
    while LOG_BUSY.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() && spins < 20_000_000 {
        spins += 1;
        core::hint::spin_loop();
    }
    let _ = fmt::Write::write_fmt(&mut Writer, format_args!("{args}\n"));
    LOG_BUSY.store(false, Ordering::Release);
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {{
        $crate::console::log_line(format_args!($($arg)*));
    }};
}

pub enum Input {
    /// A scan code (set 1) from the keyboard (PS/2 or USB).
    Key(u8),
    /// A byte of a PS/2 mouse packet, which came at `at_us` (microseconds);
    /// `lost_at`: bytes before it were lost (the queue was full), the last
    /// then.
    Mouse { byte: u8, at_us: u64, lost_at: Option<u64> },
    /// A USB mouse moved (y grows downwards), turned its wheel (notches,
    /// positive away from the user; `pan`: to the right) or its buttons
    /// (bit 0 left, 1 right, 2 middle) changed.
    Pointer { dx: i32, dy: i32, wheel: i32, pan: i32, buttons: u8 },
    /// A USB tablet's pointer is at (x, y), 0..=0x7FFF across the screen.
    Tablet { x: u16, y: u16, wheel: i32, pan: i32, buttons: u8 },
}
