//! What the command interpreter needs from the system it runs on: files on
//! Windows paths, streams behind opaque handles, pipes, starting programs,
//! the clock and the console.
//!
//! The interpreter keeps the environment, the current directories and
//! everything else of its own state itself; the host only does what needs
//! a system. Paths given to the host are always full Windows paths
//! (`C:\dir\file`), already normalised, and compare case-insensitively.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// An open stream: the console's input or output, a file, NUL or one end
/// of a pipe. The host gives them out and knows what they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Handle(pub u64);

/// A started program, until it has been waited for or released.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Process(pub u64);

/// How a file is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// For reading; the file must exist.
    Read,
    /// For writing: created, or emptied when it exists.
    Write,
    /// For writing at its end: created when it does not exist.
    Append,
}

/// File attributes, as Win32 numbers them.
pub mod attr {
    pub const READONLY: u32 = 0x1;
    pub const HIDDEN: u32 = 0x2;
    pub const SYSTEM: u32 = 0x4;
    pub const DIRECTORY: u32 = 0x10;
    pub const ARCHIVE: u32 = 0x20;
    pub const REPARSE_POINT: u32 = 0x400;
    pub const NOT_INDEXED: u32 = 0x2000;
}

/// A point in local time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stamp {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub centisecond: u8,
}

/// What the file system knows about a file or a directory.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    /// [`attr`] bits.
    pub attributes: u32,
    pub size: u64,
    pub modified: Stamp,
}

impl Metadata {
    pub fn is_dir(&self) -> bool {
        self.attributes & attr::DIRECTORY != 0
    }
}

/// One entry of a directory listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// The name, as stored (no path).
    pub name: String,
    /// The 8.3 name, when the file system has one.
    pub short_name: Option<String>,
    pub meta: Metadata,
}

/// Why a host operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    FileNotFound,
    PathNotFound,
    AccessDenied,
    AlreadyExists,
    DirNotEmpty,
    InvalidName,
    SharingViolation,
    DiskFull,
    /// The file exists but is not a program the host can start.
    NotExecutable,
    /// No program is associated with the document or URL
    /// (ERROR_NO_ASSOCIATION).
    NoAssociation,
    /// Anything else, with the text to show.
    Other(String),
    /// A system error code and Windows' text for it (FormatMessage's):
    /// what CreateProcess refused with, such as ERROR_ELEVATION_REQUIRED
    /// (740, "The requested operation requires elevation.").
    System(u32, String),
}

impl Error {
    /// The message cmd.exe prints for it.
    pub fn message(&self) -> &str {
        match self {
            Error::FileNotFound => "The system cannot find the file specified.",
            Error::PathNotFound => "The system cannot find the path specified.",
            Error::AccessDenied => "Access is denied.",
            Error::AlreadyExists => "A duplicate file name exists, or the file\r\ncannot be found.",
            Error::DirNotEmpty => "The directory is not empty.",
            Error::InvalidName => "The filename, directory name, or volume label syntax is incorrect.",
            Error::SharingViolation => {
                "The process cannot access the file because it is being used by another process."
            }
            Error::DiskFull => "There is not enough space on the disk.",
            Error::NotExecutable => "The system cannot execute the specified program.",
            Error::NoAssociation => "No application is associated with the specified file for this operation.",
            Error::Other(text) | Error::System(_, text) => text,
        }
    }

    /// The system error code it stands for: what cmd.exe leaves in
    /// ERRORLEVEL when a program it found could not be started.
    pub fn code(&self) -> u32 {
        match self {
            Error::FileNotFound => 2,
            Error::PathNotFound => 3,
            Error::AccessDenied => 5,
            Error::AlreadyExists => 183,
            Error::DirNotEmpty => 145,
            Error::InvalidName => 123,
            Error::SharingViolation => 32,
            Error::DiskFull => 112,
            Error::NotExecutable => 193,
            Error::NoAssociation => 1155,
            Error::Other(_) => 1,
            Error::System(code, _) => *code,
        }
    }

    /// The error for a system error code, with Windows' text for it (or
    /// "The operation failed (error N)." for a code OTW has no text for).
    pub fn system(code: u32) -> Error {
        let text = crate::win32::misc::system_message(code).map_or_else(|| format!("The operation failed (error {code})."), str::to_string);
        Error::System(code, text)
    }
}

/// What `start` opens through the shell (ShellExecuteEx) rather than
/// starting it: a document, a folder or a URL.
#[derive(Clone, Copy, Debug)]
pub struct OpenInfo<'a> {
    /// The document (a full path when it was found), folder or URL.
    pub file: &'a str,
    /// The argument text after it.
    pub parameters: &'a str,
    /// The current directory of what opens it.
    pub directory: &'a str,
}

/// A drive's volume.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    /// Empty when the volume has no label.
    pub label: String,
    pub serial: u32,
    pub free_bytes: u64,
}

/// A program to start.
#[derive(Clone, Copy, Debug)]
pub struct StartInfo<'a> {
    /// The program file, a full path.
    pub program: &'a str,
    /// Its command line, as cmd.exe passes it: the command as typed and the
    /// argument text after it.
    pub command_line: &'a str,
    /// Its current directory.
    pub directory: &'a str,
    /// Its environment, in order (including the hidden `=C:` entries).
    pub environment: &'a [(String, String)],
    /// Its standard streams. The started program gets its own copies of
    /// them: the interpreter closes its handles when it no longer needs
    /// them, which must not close the program's. The same handle may be
    /// given for more than one stream.
    pub stdin: Handle,
    pub stdout: Handle,
    pub stderr: Handle,
    /// `start` without `/b`: the program gets a console window of its own
    /// (and the three handles may be ignored).
    pub new_console: bool,
    /// `start "title"`: the new console window's title.
    pub title: Option<&'a str>,
}

/// The system the interpreter runs on.
pub trait Host {
    /// The environment the interpreter starts with.
    fn environment(&mut self) -> Vec<(String, String)>;
    /// The directory the interpreter starts in, a full path.
    fn current_directory(&mut self) -> String;
    /// The interpreter's current directory changed (`cd`, a drive switch).
    fn current_directory_changed(&mut self, _path: &str) {}
    /// The system's name and version, for `ver` and the banner:
    /// `OTW [Version 1.0]`.
    fn version(&mut self) -> String {
        "OTW [Version 1.0]".to_string()
    }
    /// The local time now.
    fn now(&mut self) -> Stamp;

    /// What is at `path`.
    fn metadata(&mut self, path: &str) -> Result<Metadata, Error>;
    /// What a search of the directory at `path` says of its `.` and `..`
    /// (`dir`'s first two rows, #2417).
    fn dot_metadata(&mut self, path: &str) -> (Metadata, Metadata) {
        let own = self.metadata(path).unwrap_or_default();
        let up = self.metadata(&super::path::parent(path)).unwrap_or_default();
        (own, up)
    }
    /// The entries of the directory at `path`, without `.` and `..`.
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, Error>;
    /// Make a directory; its parent exists.
    fn create_dir(&mut self, path: &str) -> Result<(), Error>;
    /// Remove an empty directory.
    fn remove_dir(&mut self, path: &str) -> Result<(), Error>;
    fn remove_file(&mut self, path: &str) -> Result<(), Error>;
    /// Rename or move a file or a directory; `to` does not exist.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error>;
    /// Copy a file, replacing `to` when it exists.
    fn copy_file(&mut self, from: &str, to: &str) -> Result<(), Error>;
    /// Set a file's or directory's attributes ([`attr`] bits).
    fn set_attributes(&mut self, _path: &str, _attributes: u32) -> Result<(), Error> {
        Err(Error::AccessDenied)
    }
    /// Make `link` (a full path) another name of the file `target` (a
    /// full path), as CreateHardLink does (`mklink /h`).
    fn hard_link(&mut self, _link: &str, _target: &str) -> Result<(), Error> {
        Err(Error::system(50))
    }
    /// Make `link` (a full path) a symbolic link to `target`, as typed
    /// (relative to the link's folder or full), to a directory or a file,
    /// as CreateSymbolicLink does (`mklink`, `mklink /d`).
    fn symbolic_link(&mut self, _link: &str, _target: &str, _directory: bool) -> Result<(), Error> {
        Err(Error::system(50))
    }
    /// Make `link` (a full path) a directory junction to the full path
    /// `target` (`mklink /j`).
    fn junction(&mut self, _link: &str, _target: &str) -> Result<(), Error> {
        Err(Error::system(50))
    }
    /// The interpreter runs elevated, as an administrator (`net session`).
    fn elevated(&mut self) -> bool {
        false
    }
    /// The owner of a file or directory as `DOMAIN\name`, when the file
    /// system knows it (`dir /q`).
    fn owner(&mut self, _path: &str) -> Option<String> {
        None
    }
    /// Map a network share (`\\server\share`) to a free drive letter, the
    /// last one first, for `pushd \\server\share`.
    fn connect_share(&mut self, share: &str) -> Result<char, Error> {
        let letter = self.free_drive().ok_or(Error::system(85))?;
        self.add_connection(Some(letter), share, None, None).map(|()| letter)
    }
    /// Remove the mapping of a drive `connect_share` made.
    fn disconnect_share(&mut self, drive: char) {
        let _ = self.cancel_connection(&format!("{drive}:"));
    }
    /// The last drive letter no drive has (`net use *`, `pushd`).
    fn free_drive(&mut self) -> Option<char> {
        None
    }
    /// Connect a drive letter (or none) to a share, as `net use` does
    /// (WNetAddConnection2): with these credentials, or the user's.
    fn add_connection(&mut self, _local: Option<char>, _remote: &str, _user: Option<&str>, _password: Option<&str>) -> Result<(), Error> {
        Err(Error::system(67))
    }
    /// Remove a connection (`Z:` or `\\server\share`), as `net use
    /// /delete` does (WNetCancelConnection2).
    fn cancel_connection(&mut self, _name: &str) -> Result<(), Error> {
        Err(Error::system(2250))
    }
    /// The connections there are: drive letter (or none) and share.
    fn connections(&mut self) -> Vec<(Option<char>, String)> {
        Vec::new()
    }
    /// The volume of a drive (an upper-case letter), when there is one.
    fn volume(&mut self, _drive: char) -> Option<Volume> {
        None
    }

    /// The console's input, output and error streams (or whatever the
    /// interpreter's own standard streams are). The interpreter never
    /// closes them.
    fn std_handles(&mut self) -> [Handle; 3];
    /// Open a file.
    fn open(&mut self, path: &str, mode: OpenMode) -> Result<Handle, Error>;
    /// A stream that reads nothing and swallows what is written (NUL).
    fn open_null(&mut self) -> Handle;
    /// A new anonymous pipe: its reading end and its writing end. Reading
    /// returns end-of-file once every writing end (the interpreter's and
    /// the copies programs got) is closed.
    fn pipe(&mut self) -> Result<(Handle, Handle), Error>;
    /// Read up to `buf.len()` bytes; 0 means end of file. The console in
    /// line mode returns one line (with its `\r\n`) per read.
    fn read(&mut self, handle: Handle, buf: &mut [u8]) -> Result<usize, Error>;
    /// Read one line, without its line ending; `None` at end of file.
    /// The default reads a byte at a time.
    fn read_line(&mut self, handle: Handle) -> Result<Option<String>, Error> {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            if self.read(handle, &mut byte)? == 0 {
                if line.is_empty() {
                    return Ok(None);
                }
                break;
            }
            if byte[0] == b'\n' {
                break;
            }
            line.push(byte[0]);
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(Some(self.decode(&line)))
    }
    /// Write all of `bytes`.
    fn write(&mut self, handle: Handle, bytes: &[u8]) -> Result<(), Error>;
    fn close(&mut self, handle: Handle);
    /// Whether the handle is the console (and not a file or a pipe).
    fn is_console(&mut self, _handle: Handle) -> bool {
        false
    }
    /// Wait for a key press on the console (`pause`). The default reads a
    /// line.
    fn wait_key(&mut self, handle: Handle) {
        let _ = self.read_line(handle);
    }
    /// Wait for a key press on the console and give the key (`\r` for
    /// Enter). The default reads a line and takes its first character.
    fn read_key(&mut self, handle: Handle) -> Option<char> {
        let line = self.read_line(handle).ok()??;
        Some(line.chars().next().unwrap_or('\r'))
    }
    /// The console window's size in characters: columns and rows.
    fn console_size(&mut self) -> (usize, usize) {
        (80, 25)
    }
    /// Wait for `ms` milliseconds.
    fn sleep(&mut self, _ms: u32) {}
    /// Wait up to `ms` milliseconds for a key press on the console: the
    /// key (`\r` for Enter), or `None` when the time ran out. The default
    /// only waits.
    fn read_key_timeout(&mut self, _handle: Handle, ms: u32) -> Option<char> {
        self.sleep(ms);
        None
    }
    /// The bytes text is written as (the console's code page, or UTF-8).
    fn encode(&mut self, text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }
    /// The text bytes read from a file or a stream are.
    fn decode(&mut self, bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Start a program; it runs alongside the interpreter until waited for.
    fn start(&mut self, info: &StartInfo) -> Result<Process, Error>;
    /// Open a document, folder or URL as ShellExecuteEx does, in the
    /// program associated with it. The process that opened it, when
    /// there is one to wait for.
    fn shell_open(&mut self, _info: &OpenInfo) -> Result<Option<Process>, Error> {
        Err(Error::NoAssociation)
    }
    /// Wait for a started program to end and return its exit code.
    fn wait(&mut self, process: Process) -> u32;
    /// Let a started program run on without ever waiting for it.
    fn release(&mut self, _process: Process) {}

    /// Clear the console the handle writes to (`cls`).
    fn clear_screen(&mut self, _handle: Handle) {}
    /// Set the console window's title.
    fn set_title(&mut self, _title: &str) {}
    /// Whether the user pressed Ctrl+C or Ctrl+Break since the last call:
    /// a running batch file or loop stops.
    fn interrupted(&mut self) -> bool {
        false
    }
    /// Whether the interpreter's process is ending (not a Ctrl+C):
    /// a running batch file or loop stops at once, without asking.
    fn stopping(&mut self) -> bool {
        false
    }
}
