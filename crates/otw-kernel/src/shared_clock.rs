//! The clock fields of `KUSER_SHARED_DATA` (`0x7FFE_0000`, #2922):
//! `TickCountMultiplier` (`0x004`), `InterruptTime` (`0x008`),
//! `SystemTime` (`0x014`), `TimeZoneBias` (`0x020`) and `TickCount`
//! (`0x320`, overlaid with `TickCountQuad`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use crate::memory::SharedMemory;

/// `KUSER_SHARED_DATA.TickCountMultiplier` (`ULONG`).
pub const TICK_COUNT_MULTIPLIER_OFFSET: usize = 0x004;
/// `KUSER_SHARED_DATA.InterruptTime` (`KSYSTEM_TIME`, 12 bytes, 100 ns since boot).
pub const INTERRUPT_TIME_OFFSET: usize = 0x008;
/// `KUSER_SHARED_DATA.SystemTime` (`KSYSTEM_TIME`, 12 bytes, FILETIME UTC).
pub const SYSTEM_TIME_OFFSET: usize = 0x014;
/// `KUSER_SHARED_DATA.TimeZoneBias` (`KSYSTEM_TIME`, 12 bytes, 100 ns signed bias).
pub const TIME_ZONE_BIAS_OFFSET: usize = 0x020;
/// `KUSER_SHARED_DATA.TickCount` (`KSYSTEM_TIME`, 12 bytes) / `TickCountQuad` (`u64`).
pub const TICK_COUNT_OFFSET: usize = 0x320;

/// Scaling factor for 1 ms raw ticks (`(10_000 * (1 << 24)) / 10_000 = 1 << 24`):
/// `(TickCount * TickCountMultiplier) >> 24` gives milliseconds directly.
pub const TICK_COUNT_MULTIPLIER: u32 = 1 << 24;

/// Minimum bytes of `KUSER_SHARED_DATA` touched by the clock fields (`0x320 + 12`).
const REQUIRED_LEN: usize = TICK_COUNT_OFFSET + 12;

/// A snapshot of the clocks published in `KUSER_SHARED_DATA`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SharedClockValues {
    /// 100 ns units since the machine started (`QueryInterruptTime`).
    pub interrupt_time: u64,
    /// 100 ns units since 1601-01-01 UTC (`GetSystemTimeAsFileTime`).
    pub system_time: u64,
    /// 100 ns units to add to local time for UTC (`LocalTime = SystemTime - TimeZoneBias`).
    pub time_zone_bias: i64,
    /// Milliseconds since the machine started (`GetTickCount64`).
    pub tick_count: u64,
    /// A unit test controls this thread's clock: background wall-clock ticks leave it alone.
    pub pinned: bool,
}

#[cfg(feature = "std")]
fn raw_host_clocks() -> (u64, u64) {
    static BOOT: OnceLock<std::time::Instant> = OnceLock::new();
    let uptime_us = BOOT.get_or_init(std::time::Instant::now).elapsed().as_micros() as u64;
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (uptime_us, crate::platform::filetime::from_unix(since))
}

impl SharedClockValues {
    pub const fn of(uptime_us: u64, system_time: u64, time_zone_bias: i64) -> Self {
        Self {
            interrupt_time: uptime_us.saturating_mul(10),
            system_time,
            time_zone_bias,
            tick_count: uptime_us / 1000,
            pinned: false,
        }
    }

    pub const fn with_pinned(mut self, pinned: bool) -> Self {
        self.pinned = pinned;
        self
    }

    pub fn baremetal_now(uptime_us: u64, clock_base_us: u64, time_zone_bias: i64) -> Self {
        let system_time = crate::platform::filetime::from_unix_us(clock_base_us.saturating_add(uptime_us));
        Self::of(uptime_us, system_time, time_zone_bias)
    }

    pub fn host_now() -> Self {
        #[cfg(feature = "std")]
        {
            let (uptime_us, system_time) = raw_host_clocks();
            return Self::of(uptime_us, system_time, 0);
        }
        #[cfg(not(feature = "std"))]
        {
            let sys = crate::platform::system();
            Self::of(sys.now_us(), crate::platform::filetime::from_unix_us(sys.unix_time_us()), 0)
        }
    }
}

fn put_ksystem_time(page: &mut [u8], offset: usize, value: u64) {
    let low = (value as u32).to_le_bytes();
    let high = ((value >> 32) as u32).to_le_bytes();
    page[offset..offset + 4].copy_from_slice(&low);
    page[offset + 4..offset + 8].copy_from_slice(&high);
    page[offset + 8..offset + 12].copy_from_slice(&high);
}

/// Write `TickCountMultiplier` and the four `KSYSTEM_TIME` fields into `page`.
pub fn write_to_slice(page: &mut [u8], values: SharedClockValues) {
    if page.len() < REQUIRED_LEN {
        return;
    }
    page[TICK_COUNT_MULTIPLIER_OFFSET..TICK_COUNT_MULTIPLIER_OFFSET + 4]
        .copy_from_slice(&TICK_COUNT_MULTIPLIER.to_le_bytes());
    put_ksystem_time(page, INTERRUPT_TIME_OFFSET, values.interrupt_time);
    put_ksystem_time(page, SYSTEM_TIME_OFFSET, values.system_time);
    put_ksystem_time(page, TIME_ZONE_BIAS_OFFSET, values.time_zone_bias as u64);
    put_ksystem_time(page, TICK_COUNT_OFFSET, values.tick_count);
}

/// Read a `KSYSTEM_TIME` (`LowPart`, `High1Time`, `High2Time`) at `offset` in `page`:
/// `(combined_u64, high1, high2)`.
pub fn read_ksystem_time(page: &[u8], offset: usize) -> Option<(u64, i32, i32)> {
    let slice = page.get(offset..offset + 12)?;
    let low = u32::from_le_bytes(slice[0..4].try_into().ok()?);
    let high1 = i32::from_le_bytes(slice[4..8].try_into().ok()?);
    let high2 = i32::from_le_bytes(slice[8..12].try_into().ok()?);
    Some(((u64::from(high1 as u32) << 32) | u64::from(low), high1, high2))
}

/// Write one `KSYSTEM_TIME` at `base + offset` in the lock-free `High2Time`,
/// `LowPart`, `High1Time` order so readers checking `High1Time == High2Time`
/// never observe a torn 64-bit value. Caller must hold single-writer `updating`.
///
/// # Safety
/// `base` must be 4-byte aligned and valid for `REQUIRED_LEN` writable bytes.
unsafe fn write_ksystem_time_atomic(base: *mut u8, offset: usize, value: u64) {
    let low_slot = AtomicU32::from_ptr(base.add(offset) as *mut u32);
    let high1_slot = AtomicU32::from_ptr(base.add(offset + 4) as *mut u32);
    let high2_slot = AtomicU32::from_ptr(base.add(offset + 8) as *mut u32);
    let low = value as u32;
    let high = (value >> 32) as u32;
    if high1_slot.load(Ordering::Relaxed) == high && high2_slot.load(Ordering::Relaxed) == high {
        low_slot.store(low, Ordering::Release);
        return;
    }
    high2_slot.store(high, Ordering::Release);
    core::sync::atomic::fence(Ordering::SeqCst);
    low_slot.store(low, Ordering::Release);
    core::sync::atomic::fence(Ordering::SeqCst);
    high1_slot.store(high, Ordering::Release);
}

/// Keeps a process's mapped `KUSER_SHARED_DATA` clock fields current.
pub struct SharedClock {
    target: OnceLock<(Arc<SharedMemory>, usize)>,
    updating: AtomicBool,
    #[cfg(feature = "std")]
    system_offset_100ns: core::sync::atomic::AtomicI64,
    #[cfg(feature = "std")]
    uptime_offset_us: core::sync::atomic::AtomicI64,
    #[cfg(feature = "std")]
    bias_100ns: core::sync::atomic::AtomicI64,
    #[cfg(feature = "std")]
    pinned: AtomicBool,
}

impl Default for SharedClock {
    fn default() -> Self {
        Self::empty()
    }
}

impl SharedClock {
    const fn empty() -> Self {
        Self {
            target: OnceLock::new(),
            updating: AtomicBool::new(false),
            #[cfg(feature = "std")]
            system_offset_100ns: core::sync::atomic::AtomicI64::new(0),
            #[cfg(feature = "std")]
            uptime_offset_us: core::sync::atomic::AtomicI64::new(0),
            #[cfg(feature = "std")]
            bias_100ns: core::sync::atomic::AtomicI64::new(0),
            #[cfg(feature = "std")]
            pinned: AtomicBool::new(false),
        }
    }

    pub fn new() -> Arc<Self> {
        Arc::new(Self::empty())
    }

    pub fn of_page(memory: Arc<SharedMemory>, offset: usize, initial: SharedClockValues) -> Self {
        let clock = Self::empty();
        if offset.saturating_add(REQUIRED_LEN) <= memory.len() && (memory.pointer(offset) as usize) % 4 == 0 {
            let _ = clock.target.set((memory, offset));
            clock.update(initial);
        }
        clock
    }

    pub fn bind(self: &Arc<Self>, memory: Arc<SharedMemory>, offset: usize, initial: SharedClockValues) {
        if offset.saturating_add(REQUIRED_LEN) > memory.len() || (memory.pointer(offset) as usize) % 4 != 0 {
            return;
        }
        let _ = self.target.set((memory, offset));
        self.update(initial);
        #[cfg(feature = "std")]
        if !initial.pinned {
            register_ticker(Arc::downgrade(self));
        }
    }

    fn write_locked(&self, values: SharedClockValues) {
        let Some((memory, offset)) = self.target.get() else { return };
        let base = memory.pointer(*offset);
        // SAFETY: `bind` / `of_page` checked bounds (`REQUIRED_LEN`) and 4-byte alignment;
        // `self.updating` serializes writers.
        unsafe {
            AtomicU32::from_ptr(base.add(TICK_COUNT_MULTIPLIER_OFFSET) as *mut u32)
                .store(TICK_COUNT_MULTIPLIER, Ordering::Relaxed);
            write_ksystem_time_atomic(base, INTERRUPT_TIME_OFFSET, values.interrupt_time);
            write_ksystem_time_atomic(base, SYSTEM_TIME_OFFSET, values.system_time);
            write_ksystem_time_atomic(base, TIME_ZONE_BIAS_OFFSET, values.time_zone_bias as u64);
            write_ksystem_time_atomic(base, TICK_COUNT_OFFSET, values.tick_count);
        }
    }

    #[cfg(feature = "std")]
    fn record_deltas(&self, values: SharedClockValues) {
        let (host_uptime_us, host_sys) = raw_host_clocks();
        let sys_diff = (values.system_time as i128 - host_sys as i128)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let up_us = values.interrupt_time / 10;
        let up_diff = (up_us as i128 - host_uptime_us as i128)
            .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        self.system_offset_100ns.store(sys_diff, Ordering::Relaxed);
        self.uptime_offset_us.store(up_diff, Ordering::Relaxed);
        self.bias_100ns.store(values.time_zone_bias, Ordering::Relaxed);
        self.pinned.store(values.pinned, Ordering::Relaxed);
    }

    /// Update the page's clock fields, waiting briefly if another writer is mid-update.
    pub fn update(&self, values: SharedClockValues) {
        if self.target.get().is_none() {
            return;
        }
        #[cfg(feature = "std")]
        self.record_deltas(values);
        while self
            .updating
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        self.write_locked(values);
        self.updating.store(false, Ordering::Release);
    }

    /// Non-blocking update for timer interrupt handlers and the host ticker:
    /// skips if another writer is updating this page right now.
    pub fn try_update(&self, values: SharedClockValues) {
        if self.target.get().is_none() {
            return;
        }
        if self
            .updating
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        self.write_locked(values);
        self.updating.store(false, Ordering::Release);
    }

    /// Refresh from the host clock plus the process's last known clock/zone deltas
    /// (for lockless calls and the 1 ms host ticker, when no unit test pinned the clock).
    #[cfg(feature = "std")]
    pub fn tick_from_host(&self) {
        if self.target.get().is_none() || self.pinned.load(Ordering::Relaxed) {
            return;
        }
        let (host_uptime_us, host_sys) = raw_host_clocks();
        let sys_diff = self.system_offset_100ns.load(Ordering::Relaxed);
        let up_diff = self.uptime_offset_us.load(Ordering::Relaxed);
        let bias = self.bias_100ns.load(Ordering::Relaxed);
        let uptime_us = (host_uptime_us as i128 + up_diff as i128).max(0) as u64;
        let system_time = (host_sys as i128 + sys_diff as i128).max(0) as u64;
        self.try_update(SharedClockValues::of(uptime_us, system_time, bias));
    }

    #[cfg(test)]
    pub(crate) fn hold_updating(&self) {
        self.updating.store(true, Ordering::SeqCst);
    }

    #[cfg(test)]
    pub(crate) fn release_updating(&self) {
        self.updating.store(false, Ordering::SeqCst);
    }
}

#[cfg(feature = "std")]
struct Ticker {
    clocks: ::std::sync::Mutex<Vec<std::sync::Weak<SharedClock>>>,
    wake: ::std::sync::Condvar,
}

#[cfg(feature = "std")]
fn register_ticker(clock: std::sync::Weak<SharedClock>) {
    static TICKER: OnceLock<Arc<Ticker>> = OnceLock::new();
    let ticker = TICKER.get_or_init(|| {
        let ticker = Arc::new(Ticker {
            clocks: ::std::sync::Mutex::new(Vec::new()),
            wake: ::std::sync::Condvar::new(),
        });
        let bg = ticker.clone();
        let _ = ::std::thread::Builder::new().name("otw-clock".into()).spawn(move || loop {
            let live: Vec<Arc<SharedClock>> = {
                let mut list = bg.clocks.lock().unwrap_or_else(|p| p.into_inner());
                loop {
                    let mut live = Vec::with_capacity(list.len());
                    list.retain(|weak| match weak.upgrade() {
                        Some(arc) => {
                            live.push(arc);
                            true
                        }
                        None => false,
                    });
                    if !live.is_empty() {
                        break live;
                    }
                    list = bg.wake.wait(list).unwrap_or_else(|p| p.into_inner());
                }
            };
            for item in &live {
                item.tick_from_host();
            }
            drop(live);
            ::std::thread::sleep(::std::time::Duration::from_millis(1));
        });
        ticker
    });
    let mut list = ticker.clocks.lock().unwrap_or_else(|p| p.into_inner());
    list.push(clock);
    ticker.wake.notify_one();
}

#[cfg(test)]
#[path = "shared_clock_tests.rs"]
mod tests;
