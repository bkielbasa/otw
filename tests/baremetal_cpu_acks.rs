//! Interrupting the other processors and waiting for each one's answer
//! (`baremetal/src/cpu_acks.rs`: TLB shootdowns and the memory barrier
//! across processors, #468), tested here on the host: the kernel crate
//! itself only builds for bare metal. The unit tests are in the file.

#[path = "../baremetal/src/cpu_acks.rs"]
mod cpu_acks;
