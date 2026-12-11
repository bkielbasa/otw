//! How an x86_64 CPU finds its own index (`apic::cpu_index`), chosen from
//! what CPUID says it has. Kept apart from the instructions so the host
//! can test the choice (`tests/baremetal_index_source.rs`).
//!
//! The index is asked for on every lock and unlock (each task counts the
//! locks it holds, #349) and by everything that looks for the running task,
//! millions of times a second while Firefox starts. Under KVM on a Zen 3
//! host (#367): reading the APIC id is a VM exit (1-2 us, #102); `rdtscp`
//! stays in the guest but takes ~51 cycles, as it reads the time-stamp
//! counter too; `rdpid` reads only TSC_AUX, ~1.6 cycles.

/// Where the index comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// Looked up by the local APIC's id (a VM exit under a hypervisor).
    ApicId,
    /// TSC_AUX (the index plus one), by `rdtscp`.
    Rdtscp,
    /// TSC_AUX by `rdpid` (written as for `rdtscp`).
    Rdpid,
}

/// The source, from CPUID: `max_leaf` (leaf 0, EAX), `leaf7_ecx` (leaf 7
/// sub-leaf 0, ECX; bit 22: rdpid), `max_extended` (leaf 0x8000_0000, EAX)
/// and `extended_edx` (leaf 0x8000_0001, EDX; bit 27: rdtscp). TSC_AUX is
/// written only where `rdtscp` is (a CPU with `rdpid` has it too, but
/// without `rdtscp` the MSR is not known to be there).
pub fn source(max_leaf: u32, leaf7_ecx: u32, max_extended: u32, extended_edx: u32) -> Source {
    let rdtscp = max_extended >= 0x8000_0001 && extended_edx & (1 << 27) != 0;
    let rdpid = max_leaf >= 7 && leaf7_ecx & (1 << 22) != 0;
    match (rdtscp, rdpid) {
        (true, true) => Source::Rdpid,
        (true, false) => Source::Rdtscp,
        (false, _) => Source::ApicId,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RDTSCP: u32 = 1 << 27;
    const RDPID: u32 = 1 << 22;

    #[test]
    fn rdpid_when_the_cpu_has_both() {
        // QEMU -cpu host on a Zen 3 (mini2) reports both.
        assert_eq!(source(0x10, RDPID, 0x8000_0020, RDTSCP), Source::Rdpid);
    }

    #[test]
    fn rdtscp_without_rdpid() {
        assert_eq!(source(0x10, 0, 0x8000_0008, RDTSCP), Source::Rdtscp);
        // The bit means nothing where leaf 7 is not there.
        assert_eq!(source(6, RDPID, 0x8000_0008, RDTSCP), Source::Rdtscp);
    }

    #[test]
    fn the_apic_id_without_rdtscp() {
        assert_eq!(source(0x10, RDPID, 0x8000_0008, 0), Source::ApicId);
        // Leaf 0x8000_0001 not there: its EDX is not looked at.
        assert_eq!(source(0x10, RDPID, 0x8000_0000, RDTSCP), Source::ApicId);
    }
}
