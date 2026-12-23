//! What the desktop's frames cost and when the next is due, and how the
//! framebuffer's mapping is read (`baremetal/src/desktop/frames.rs`,
//! #1770), tested here on the host: the kernel crate itself only builds
//! for bare metal. The unit tests are in the file.

extern crate alloc;

#[allow(dead_code)]
#[path = "../baremetal/src/desktop/frames.rs"]
mod frames;
