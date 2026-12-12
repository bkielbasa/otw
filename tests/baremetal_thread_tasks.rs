//! Whether a process's threads get kernel tasks of their own
//! (`baremetal/src/thread_tasks.rs`, #373), tested here on the host: the
//! kernel crate itself only builds for bare metal. The unit tests are in
//! the file.

#[path = "../baremetal/src/thread_tasks.rs"]
mod thread_tasks;
