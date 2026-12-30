//! Which ready task a CPU takes next, and when a timer tick in a
//! program's code leaves it for a sleeper that is due
//! (`baremetal/src/ready_queue.rs`, `baremetal/src/sleep_due.rs`, #3008),
//! tested here on the host: the kernel crate itself only builds for bare
//! metal. The unit tests are next to the files; `sched_model.rs` runs the
//! two together as the scheduler uses them.

extern crate alloc;

#[path = "../baremetal/src/ready_queue.rs"]
mod ready_queue;
#[path = "../baremetal/src/sleep_due.rs"]
mod sleep_due;

#[path = "../baremetal/src/sched_model_tests.rs"]
mod sched_model;
