//! Minimal AArch64 interrupt controller & Generic Timer stubs (replaced in Task 6).

#![allow(dead_code)]

pub const MAX_CPUS: usize = 256;

pub fn init_boot_cpu(_machine: &crate::acpi::Machine) {}

pub fn init_secondary_cpu() {}

pub fn cpu_index() -> usize {
    0
}

pub fn cpu_count() -> usize {
    1
}

pub fn start_timer(_hz: u32) {}

pub fn now_us() -> u64 {
    0
}

pub fn delay_us(us: u64) {
    for _ in 0..us {
        core::hint::spin_loop();
    }
}

pub fn tsc_mhz() -> u64 {
    1
}

pub fn wake_cpu(_index: usize) {}

pub fn send_sgi(_index: usize, _sgi: u8) {}

pub fn handle_irq(_from_el0: bool, _elr: u64) {}

pub fn x2apic() -> bool {
    false
}

pub fn apic_id() -> u32 {
    0
}

pub fn apic_id_of(index: usize) -> Option<u32> {
    (index == 0).then_some(0)
}

pub fn send_ipi(_target: u32, _command: u32) {}
