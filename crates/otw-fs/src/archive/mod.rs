//! Archives and compression: deflate both ways, CRC-32, and ZIP files
//! (read and written), as the shell's "Compress to ZIP file" and "Extract
//! all" use them. Everything here works without `std` (it is built into
//! the kernel) and reads and writes through `io::Read`/`Write`/`Seek`, a
//! piece at a time, so large files go through without being held whole.

pub mod crc32;
pub mod deflate;
pub mod inflate;
pub mod xpress;
pub mod zip;
