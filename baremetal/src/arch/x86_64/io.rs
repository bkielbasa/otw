//! Port I/O and the simple devices every PC has: the serial port (the
//! kernel's log), the PS/2 controller (keyboard and mouse) and the CMOS
//! clock.

use core::arch::asm;

pub unsafe fn outb(port: u16, value: u8) {
    asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags));
}

pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags));
    value
}

// ── Serial port COM1: the kernel log ──

const COM1: u16 = 0x3F8;

pub fn serial_init() {
    unsafe {
        outb(COM1 + 1, 0x00); // no interrupts
        outb(COM1 + 3, 0x80); // divisor follows
        outb(COM1, 0x01); // 115200 baud
        outb(COM1 + 1, 0x00);
        outb(COM1 + 3, 0x03); // 8 bits, no parity, one stop bit
        outb(COM1 + 2, 0xC7); // FIFO on
        outb(COM1 + 4, 0x03);
    }
}

fn serial_write(byte: u8) {
    unsafe {
        let mut spins = 0;
        while inb(COM1 + 5) & 0x20 == 0 && spins < 100_000 {
            spins += 1;
        }
        outb(COM1, byte);
    }
}

pub fn serial_write_str(s: &str) {
    for byte in s.bytes() {
        if byte == b'\n' {
            serial_write(b'\r');
        }
        serial_write(byte);
    }
}

#[allow(unused_imports)]
pub use crate::console::{log_line, Input};

// ── PS/2 controller ──

const PS2_DATA: u16 = 0x60;
const PS2_STATUS: u16 = 0x64;

fn ps2_wait_write() {
    for _ in 0..100_000 {
        if unsafe { inb(PS2_STATUS) } & 2 == 0 {
            return;
        }
    }
}

fn ps2_wait_read() -> bool {
    for _ in 0..100_000 {
        if unsafe { inb(PS2_STATUS) } & 1 != 0 {
            return true;
        }
    }
    false
}

fn ps2_command(command: u8) {
    ps2_wait_write();
    unsafe { outb(PS2_STATUS, command) };
}

fn ps2_mouse_write(value: u8) -> Option<u8> {
    ps2_command(0xD4);
    ps2_wait_write();
    unsafe { outb(PS2_DATA, value) };
    ps2_wait_read().then(|| unsafe { inb(PS2_DATA) })
}

/// Turn on the mouse port and the mouse's reports. Whether a PS/2 controller
/// is there at all (many new machines have none: USB, `crate::usb`).
pub fn ps2_init() -> bool {
    // No controller: the status port reads all ones.
    if unsafe { inb(PS2_STATUS) } == 0xFF {
        return false;
    }
    PRESENT.store(true, core::sync::atomic::Ordering::Release);
    // Empty the output buffer.
    for _ in 0..32 {
        if unsafe { inb(PS2_STATUS) } & 1 == 0 {
            break;
        }
        unsafe { inb(PS2_DATA) };
    }
    ps2_command(0xA8); // enable the mouse port
    ps2_command(0x20); // read the configuration byte
    let config = if ps2_wait_read() { unsafe { inb(PS2_DATA) } } else { 0 };
    // Keep translation (scan code set 1), both ports on; interrupts as
    // `ps2_route_interrupts` decides (off until then: the kernel polls).
    let config = (config | 0x40) & !0x03 & !0x20 & !0x10;
    ps2_command(0x60);
    ps2_wait_write();
    unsafe { outb(PS2_DATA, config) };
    ps2_mouse_write(0xF6); // defaults
    // An IntelliMouse (a wheel) answers this knock (sample rates 200, 100,
    // 80) by calling itself mouse 3, and sends 4-byte packets from then on
    // (one left as mouse 4, with 5 buttons, says so).
    for rate in [200, 100, 80] {
        ps2_mouse_write(0xF3);
        ps2_mouse_write(rate);
    }
    if ps2_mouse_write(0xF2) == Some(0xFA) && ps2_wait_read() {
        let id = unsafe { inb(PS2_DATA) };
        if matches!(id, 3 | 4) {
            MOUSE_ID.store(id, core::sync::atomic::Ordering::Release);
            crate::log!("OTW kernel: the PS/2 mouse has a wheel (mouse {id})");
        }
    }
    ps2_mouse_write(0xF3);
    ps2_mouse_write(100); // back to the usual rate
    ps2_mouse_write(0xF4); // report movement
    true
}

/// Turn the PS/2 keyboard's lights on or off (bit 0 Scroll, 1 Num, 2
/// Caps Lock). Its answers (0xFA) come as keyboard bytes, which the
/// desktop passes over.
pub fn ps2_set_lights(lights: u8) {
    if !PRESENT.load(core::sync::atomic::Ordering::Acquire) {
        return;
    }
    ps2_wait_write();
    unsafe { outb(PS2_DATA, 0xED) };
    // The keyboard takes the value after it acknowledged the command.
    crate::apic::delay_us(2000);
    ps2_wait_write();
    unsafe { outb(PS2_DATA, lights & 7) };
}

/// What the PS/2 mouse said it is: 0 a plain mouse (3-byte packets), 3 or
/// 4 one with a wheel (4-byte packets, `crate::ps2mouse`).
pub fn ps2_mouse_id() -> u8 {
    MOUSE_ID.load(core::sync::atomic::Ordering::Acquire)
}

/// The next byte from the keyboard or mouse: from what the interrupt
/// handler collected, or straight from the controller while it does not
/// interrupt.
pub fn ps2_poll() -> Option<Input> {
    use core::sync::atomic::Ordering;
    // No controller (its ports read all ones: "a byte waiting", forever).
    if !PRESENT.load(Ordering::Acquire) {
        return None;
    }
    if INTERRUPTS.load(Ordering::Acquire) {
        let tail = TAIL.load(Ordering::Acquire);
        if tail == HEAD.load(Ordering::Acquire) {
            return None;
        }
        let entry = RING[tail % RING.len()].load(Ordering::Acquire);
        let at_us = RING_AT[tail % RING.len()].load(Ordering::Relaxed);
        if crate::profile::on() {
            crate::latency::PS2.add(crate::apic::now_us().saturating_sub(at_us));
        }
        TAIL.store(tail + 1, Ordering::Release);
        let byte = entry as u8;
        // (Lost again since, the later time: a pause is only shorter.)
        let lost_at = (entry & 0x200 != 0).then(|| MOUSE_LOST_AT.load(Ordering::Relaxed));
        return Some(if entry & 0x100 != 0 { Input::Mouse { byte, at_us, lost_at } } else { Input::Key(byte) });
    }
    let status = unsafe { inb(PS2_STATUS) };
    if status & 1 == 0 {
        return None;
    }
    let byte = unsafe { inb(PS2_DATA) };
    Some(if status & 0x20 != 0 { Input::Mouse { byte, at_us: crate::apic::now_us(), lost_at: None } } else { Input::Key(byte) })
}

use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU8, AtomicUsize};

/// A PS/2 controller is there (`ps2_init`).
static PRESENT: AtomicBool = AtomicBool::new(false);
static MOUSE_ID: AtomicU8 = AtomicU8::new(0);
static INTERRUPTS: AtomicBool = AtomicBool::new(false);
/// Bytes the interrupt handler read (bit 8: from the mouse; bit 9: mouse
/// bytes before it were lost, the ring being full); the handler adds at
/// HEAD, the desktop takes from TAIL.
static RING: [AtomicU16; 512] = [const { AtomicU16::new(0) }; 512];
/// When each byte came.
static RING_AT: [core::sync::atomic::AtomicU64; 512] = [const { core::sync::atomic::AtomicU64::new(0) }; 512];
/// Mouse bytes were lost since the last one the ring took; when the last
/// was.
static MOUSE_LOST: AtomicBool = AtomicBool::new(false);
static MOUSE_LOST_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static HEAD: AtomicUsize = AtomicUsize::new(0);
static TAIL: AtomicUsize = AtomicUsize::new(0);

pub const KEYBOARD_VECTOR: u8 = 40;
pub const MOUSE_VECTOR: u8 = 41;

/// The keyboard or mouse interrupted: collect what it has.
pub fn ps2_interrupt() {
    use core::sync::atomic::Ordering;
    static ENDS: crate::ps2mouse::PacketEnds = crate::ps2mouse::PacketEnds::new();
    let mut wakes = false;
    for _ in 0..16 {
        let status = unsafe { inb(PS2_STATUS) };
        if status & 1 == 0 {
            break;
        }
        let byte = unsafe { inb(PS2_DATA) } as u16;
        let mouse = status & 0x20 != 0;
        wakes |= !mouse || ENDS.ends(MOUSE_ID.load(Ordering::Relaxed), byte as u8, crate::apic::now_us());
        let head = HEAD.load(Ordering::Relaxed);
        if head - TAIL.load(Ordering::Acquire) < RING.len() {
            let lost = mouse && MOUSE_LOST.swap(false, Ordering::Relaxed);
            let entry = byte | if mouse { 0x100 } else { 0 } | if lost { 0x200 } else { 0 };
            RING_AT[head % RING.len()].store(crate::apic::now_us(), Ordering::Relaxed);
            RING[head % RING.len()].store(entry, Ordering::Release);
            HEAD.store(head + 1, Ordering::Release);
        } else {
            // A mouse byte lost puts its packets out of step.
            if mouse {
                MOUSE_LOST_AT.store(crate::apic::now_us(), Ordering::Relaxed);
                MOUSE_LOST.store(true, Ordering::Relaxed);
            }
            crate::latency::DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
    // The desktop takes it now, not at its next timer tick (#2272): a key,
    // or the mouse's packet once it is whole.
    if wakes {
        crate::desktop::wakeup::input(true);
    }
}

/// Wire the keyboard (IRQ 1) and mouse (IRQ 12) through the I/O APIC to
/// this CPU, and let the controller interrupt.
pub fn ps2_route_interrupts(machine: &crate::acpi::Machine) {
    use core::sync::atomic::Ordering;
    let mut routed = 0;
    for (irq, vector) in [(1u8, KEYBOARD_VECTOR), (12u8, MOUSE_VECTOR)] {
        // An override names the line and its polarity and trigger.
        let (line, flags) = machine
            .overrides
            .iter()
            .find(|(source, _, _)| *source == irq)
            .map(|&(_, line, flags)| (line, flags))
            .unwrap_or((irq as u32, 0));
        let Some(&(base, first)) = machine.io_apics.iter().find(|(base, first)| {
            line >= *first && line < first + io_apic_lines(*base)
        }) else {
            continue;
        };
        let mut low = vector as u32;
        if flags & 0x3 == 0x3 {
            low |= 1 << 13; // active low
        }
        if flags & 0xC == 0xC {
            low |= 1 << 15; // level
        }
        let index = line - first;
        let apic_id = crate::apic::apic_id();
        io_apic_write(base, 0x11 + 2 * index, apic_id << 24);
        io_apic_write(base, 0x10 + 2 * index, low);
        routed += 1;
    }
    if routed == 2 {
        INTERRUPTS.store(true, Ordering::Release);
        ps2_command(0x20);
        let config = if ps2_wait_read() { unsafe { inb(PS2_DATA) } } else { 0x40 };
        ps2_command(0x60);
        ps2_wait_write();
        unsafe { outb(PS2_DATA, config | 0x03) };
        crate::log!("OTW kernel: keyboard and mouse interrupt");
    }
}

pub(crate) fn io_apic_lines(base: u64) -> u32 {
    ((io_apic_read(base, 1) >> 16) & 0xFF) + 1
}

pub(crate) fn io_apic_read(base: u64, register: u32) -> u32 {
    let base = crate::arch::map_device(base, 0x20);
    unsafe {
        core::ptr::write_volatile(base as *mut u32, register);
        core::ptr::read_volatile((base + 0x10) as *const u32)
    }
}

pub(crate) fn io_apic_write(base: u64, register: u32, value: u32) {
    let base = crate::arch::map_device(base, 0x20);
    unsafe {
        core::ptr::write_volatile(base as *mut u32, register);
        core::ptr::write_volatile((base + 0x10) as *mut u32, value);
    }
}

// ── CMOS real-time clock ──

fn cmos(register: u8) -> u8 {
    unsafe {
        outb(0x70, register);
        inb(0x71)
    }
}

/// The time of day (hours, minutes, seconds) from the CMOS clock.
pub fn rtc_time() -> (u8, u8, u8) {
    while cmos(0x0A) & 0x80 != 0 {}
    let (mut s, mut m, mut h) = (cmos(0x00), cmos(0x02), cmos(0x04));
    let status_b = cmos(0x0B);
    if status_b & 0x04 == 0 {
        let bcd = |v: u8| (v & 0x0F) + (v >> 4) * 10;
        s = bcd(s);
        m = bcd(m);
        h = bcd(h & 0x7F) | (h & 0x80);
    }
    if status_b & 0x02 == 0 && h & 0x80 != 0 {
        h = ((h & 0x7F) + 12) % 24;
    }
    (h, m, s)
}

fn cmos_write(register: u8, value: u8) {
    unsafe {
        outb(0x70, register);
        outb(0x71, value);
    }
}

/// Set the CMOS clock to `unix` (UTC), in the form it keeps (BCD or
/// binary, 12 or 24 hours), its updates held while it is written.
pub fn rtc_set_unix_time(unix: u64) {
    let days = (unix / 86_400) as i64;
    let of_day = unix % 86_400;
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let weekday = (days + 4).rem_euclid(7) + 1;
    let status_b = cmos(0x0B);
    let binary = status_b & 0x04 != 0;
    let encode = |v: u8| if binary { v } else { (v / 10) << 4 | (v % 10) };
    let (h, m, s) = ((of_day / 3600) as u8, (of_day % 3600 / 60) as u8, (of_day % 60) as u8);
    let hour = if status_b & 0x02 != 0 {
        encode(h)
    } else {
        // 12 hours: 12 for 0, the top bit for the afternoon.
        let twelve = match h % 12 {
            0 => 12,
            x => x,
        };
        encode(twelve) | if h >= 12 { 0x80 } else { 0 }
    };
    while cmos(0x0A) & 0x80 != 0 {}
    // SET: the clock stops counting while it is written.
    cmos_write(0x0B, status_b | 0x80);
    cmos_write(0x00, encode(s));
    cmos_write(0x02, encode(m));
    cmos_write(0x04, hour);
    cmos_write(0x06, encode(weekday as u8));
    cmos_write(0x07, encode(day as u8));
    cmos_write(0x08, encode(month as u8));
    cmos_write(0x09, encode(year.rem_euclid(100) as u8));
    cmos_write(0x0B, status_b & !0x80);
}

/// Seconds since 1970 from the CMOS clock (taken as UTC).
pub fn rtc_unix_time() -> u64 {
    while cmos(0x0A) & 0x80 != 0 {}
    let status_b = cmos(0x0B);
    let bcd = |v: u8| if status_b & 0x04 == 0 { (v & 0x0F) + (v >> 4) * 10 } else { v };
    let (h, m, s) = rtc_time();
    let day = bcd(cmos(0x07)) as i64;
    let month = bcd(cmos(0x08)) as i64;
    let year = 2000 + bcd(cmos(0x09)) as i64;
    // Days from a civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400 + h as i64 * 3600 + m as i64 * 60 + s as i64).max(0) as u64
}
