//! Minimal AArch64 PSCI SMP & power stubs (replaced in Task 6).

#![allow(dead_code)]

pub fn start_others(_machine: &crate::acpi::Machine) {}

pub fn psci_system_off() {}

pub fn psci_system_reset() {}
