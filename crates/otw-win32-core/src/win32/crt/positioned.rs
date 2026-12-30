//! A host file read and written at a place of the caller's, whatever the
//! file's position is and without moving it (#2968).
//!
//! A program's handle, its duplicates, the handle a mapping keeps of the
//! file and the one a view's pages are read through are copies of one
//! host descriptor: they share one position. A read or write that first
//! moves the position and then transfers is two steps, and a file call
//! does its disk work without the process's lock (`slow`): another
//! thread's step between the two (its own read or write at an offset, a
//! view's pages written back) moved the position, and the bytes went to,
//! or came from, the other thread's place. qBittorrent lost a piece so:
//! written where the next piece then overwrote it, its own place left
//! zeros. Here the place goes with the transfer, in one step of the
//! host's (`pread`, `pwrite`).

use ::std::fs::File;
use ::std::io;

/// Up to `buffer.len()` bytes from `at`: how many (0 at the end).
#[cfg(unix)]
fn read_once(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    ::std::os::unix::fs::FileExt::read_at(file, buffer, at)
}

#[cfg(unix)]
fn write_once(file: &File, bytes: &[u8], at: u64) -> io::Result<usize> {
    ::std::os::unix::fs::FileExt::write_at(file, bytes, at)
}

/// (A host without `pread`: the position moved and put back, as before.)
#[cfg(not(unix))]
fn read_once(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    use io::{Read, Seek, SeekFrom};
    let mut file = file;
    let position = file.stream_position()?;
    file.seek(SeekFrom::Start(at))?;
    let read = file.read(buffer);
    file.seek(SeekFrom::Start(position))?;
    read
}

#[cfg(not(unix))]
fn write_once(file: &File, bytes: &[u8], at: u64) -> io::Result<usize> {
    use io::{Seek, SeekFrom, Write};
    let mut file = file;
    let position = file.stream_position()?;
    file.seek(SeekFrom::Start(at))?;
    let written = file.write(bytes);
    file.seek(SeekFrom::Start(position))?;
    written
}

/// Fill `buffer` from `at` as far as the file goes: how many bytes.
pub fn read_at(file: &File, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match read_once(file, &mut buffer[filled..], at + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// All of `bytes` at `at`.
pub fn write_at(file: &File, bytes: &[u8], at: u64) -> io::Result<()> {
    let mut done = 0;
    while done < bytes.len() {
        match write_once(file, &bytes[done..], at + done as u64) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => done += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
