//! The standard library's interface, as much as the library uses, without
//! an operating system underneath (see `platform`). What only a system can
//! do — the clock, files, the log, waiting — goes to the `System` the
//! bare-metal kernel installs with `set_system`.

pub use alloc::{borrow, boxed, fmt, format, rc, slice, str, string, vec};
pub use core::{
    any, array, ascii, cell, char, clone, cmp, convert, default, f32, f64, hash, hint, iter, marker, mem, num, ops,
    option, pin, primitive, ptr, result,
};
pub use core::{assert, assert_eq, assert_ne, debug_assert, debug_assert_eq, matches, todo, unimplemented, unreachable, write, writeln};

pub mod float;

use alloc::string::String;
use alloc::vec::Vec;

/// A file or directory, as the system reports it.
#[derive(Clone, Debug, Default)]
pub struct FileInfo {
    pub name: String,
    pub directory: bool,
    pub size: u64,
    /// When it was last written: a FILETIME (100 ns since 1601, see
    /// `filetime`), to what its drive keeps (NTFS: the 100 ns; FAT: 2
    /// seconds).
    pub written: u64,
    /// When it was made: a FILETIME (0: not known, taken as `written`).
    pub created: u64,
    /// When it was last opened: a FILETIME (0: not known, taken as
    /// `written`).
    pub accessed: u64,
    /// The 8.3 name FAT keeps beside a long one (empty if none is known):
    /// paths may name the entry by it.
    pub short_name: String,
    /// FILE_ATTRIBUTE_* flags the drive keeps for it (FAT's attribute
    /// byte, NTFS's): read-only, hidden, system, archive; 0: none.
    pub attributes: u32,
    /// The file itself, whatever name reaches it: its volume and its
    /// number there (NTFS: the drive letter and the MFT record), the same
    /// for every hard link of it (#1183). None where a file has one name
    /// (FAT: its path tells it).
    pub file: Option<(u64, u64)>,
    /// How many names (hard links) it has (0: not kept, one).
    pub links: u32,
}

/// What the kernel provides. Paths are `/`-separated and absolute.
pub trait System: Send + Sync {
    /// Microseconds since the system started.
    fn now_us(&self) -> u64;
    /// Seconds since 1970 (UTC).
    fn unix_time(&self) -> u64;
    /// Microseconds since 1970 (UTC).
    fn unix_time_us(&self) -> u64 {
        self.unix_time() * 1_000_000 + self.now_us() % 1_000_000
    }
    /// Set the clock (UTC); whether it could be.
    fn set_unix_time_us(&self, _us: u64) -> bool {
        false
    }
    fn log(&self, text: &str);
    fn env(&self, name: &str) -> Option<String>;
    /// Every configuration variable (name, value).
    fn vars(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    fn sleep_us(&self, us: u64);
    fn yield_now(&self) {
        self.sleep_us(0);
    }
    /// Block the calling thread while `word` holds `expected`, until
    /// `wake(word)` or `timeout_us` passes (u64::MAX: none). It may return
    /// early (callers check again).
    fn wait_on(&self, word: &core::sync::atomic::AtomicU32, expected: u32, timeout_us: u64) {
        if word.load(core::sync::atomic::Ordering::SeqCst) == expected {
            self.sleep_us(timeout_us.min(1000));
        }
    }
    /// Name what the running thread does (for a profile); returns what it
    /// was doing, for `untag`.
    fn tag(&self, _name: &'static str) -> usize {
        0
    }
    fn untag(&self, _previous: usize) {}
    /// The running thread's file reads fill mapped pages from now (`on`)
    /// or not (`paging_in`); returns whether they did.
    fn page_in(&self, _on: bool) -> bool {
        false
    }
    /// The running thread took (`taken`) or gave up one of the library's
    /// locks (`sync::Mutex`): the kernel counts them per thread, and does
    /// not give up a thread that holds one (#349).
    fn note_lock(&self, _taken: bool) {}
    /// Wake one thread blocked on `word`, or all of them.
    fn wake(&self, _word: &core::sync::atomic::AtomicU32, _all: bool) {}
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    /// Up to `buffer.len()` bytes of the file at `path` from `offset`:
    /// how many (fewer at its end); None if it cannot be read. Read whole
    /// and cut where the system reads no parts.
    fn read_file_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        let data = self.read_file(path)?;
        let start = offset.min(data.len() as u64) as usize;
        let n = buffer.len().min(data.len() - start);
        buffer[..n].copy_from_slice(&data[start..start + n]);
        Some(n)
    }
    fn write_file(&self, path: &str, data: &[u8]) -> bool;
    /// `write_file` of an open file's contents written back (the lazy
    /// writer's, its last handle let go): what it grew by was promised
    /// (`promise`), and may take the room kept for it, which a file
    /// written by `write_file` may not (#1848).
    fn write_back_file(&self, path: &str, data: &[u8]) -> bool {
        self.write_file(path, data)
    }
    /// Change the file at `path` where it is: `size` bytes long (cut, or
    /// grown by zeros), then `parts` (offset, bytes) written over it;
    /// whether it was. Read, changed and written whole where the system
    /// writes no parts.
    fn write_file_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        let Some(mut data) = self.read_file(path) else { return false };
        crate::file_pages::patch(&mut data, size, parts) && self.write_back_file(path, &data)
    }
    /// Whether the file at `path`, `on_drive` bytes long on its drive,
    /// can be made `size` bytes long there: room on the drive (#1828).
    fn can_hold(&self, _path: &str, _on_drive: u64, _size: u64) -> bool {
        true
    }
    /// Room for the file at `path`, `from` bytes long on its drive (or as
    /// far as promised already), to grow to `to` bytes there, kept for it
    /// until `unpromise` (#1834): where the promise reaches (at least
    /// `to`), or None if its drive has no room. `u64::MAX` where there is
    /// no limit to keep.
    fn promise(&self, _path: &str, _from: u64, _to: u64) -> Option<u64> {
        Some(u64::MAX)
    }
    /// Give back what `promise` kept between `from` and `to` bytes.
    fn unpromise(&self, _path: &str, _from: u64, _to: u64) {}
    /// What was written to the drive of `path` is on its medium when this
    /// returns (its disk's write cache flushed: FlushFileBuffers, #1833):
    /// whether it is.
    fn sync_drive(&self, _path: &str) -> bool {
        true
    }
    fn info(&self, path: &str) -> Option<FileInfo>;
    /// Whether the drive of `path` tells its files apart from their names
    /// (`FileInfo::file`: it has hard links); else a file is its path, and
    /// is not looked up to be told.
    fn tells_files_apart(&self, _path: &str) -> bool {
        false
    }
    /// A path the file `file` (`FileInfo::file`) has on its drive now,
    /// whichever of its names (hard links); None once it has none.
    fn name_of(&self, _file: (u64, u64)) -> Option<String> {
        None
    }
    fn list(&self, path: &str) -> Option<Vec<FileInfo>>;
    /// The names of `components` below the directory `directory` as its
    /// drive spells them (any case, or an 8.3 alias, names an entry), as
    /// far as they are there.
    fn spell(&self, directory: &str, components: &[&str]) -> Vec<String> {
        spell_each(|path| self.info(path), directory, components)
    }
    fn create_dir(&self, path: &str) -> bool;
    fn remove(&self, path: &str) -> bool;
    fn rename(&self, from: &str, to: &str) -> bool;
    /// Give the file at `from` another name, `to` (a hard link, #1657):
    /// Err why not, `Unsupported` where its drive has none (FAT), `Other`
    /// between drives.
    fn hard_link(&self, _from: &str, _to: &str) -> Result<(), io::ErrorKind> {
        Err(io::ErrorKind::Unsupported)
    }
    /// Set the times of the file or directory at `path` (FILETIMEs, see
    /// `filetime`; None leaves one), as far as its drive keeps them;
    /// Err why not: `InvalidInput` for a time the drive cannot keep (FAT:
    /// before 1980 or after 2107, as Windows' FAT driver refuses it,
    /// #784), else `Unsupported`.
    fn set_times(&self, _path: &str, _created: Option<u64>, _accessed: Option<u64>, _written: Option<u64>) -> Result<(), io::ErrorKind> {
        Err(io::ErrorKind::Unsupported)
    }
    /// Set the read-only, hidden, system and archive attributes
    /// (FILE_ATTRIBUTE_*) of the file or directory at `path`, as far as
    /// its drive keeps them; whether they were.
    fn set_attributes(&self, _path: &str, _attributes: u32) -> bool {
        false
    }
    /// Run `f` on a thread of its own (a kernel task), which may run on
    /// another processor; false if the system has none to give
    /// (`platform::parallel`'s helpers).
    fn spawn(&self, _f: alloc::boxed::Box<dyn FnOnce() + Send + 'static>) -> bool {
        false
    }
    /// An identifier for the running thread (0 until there are threads).
    fn thread_id(&self) -> u64 {
        0
    }
    /// The network, if the machine has one.
    fn network(&self) -> Option<&dyn Network> {
        None
    }
    /// The processors in use.
    fn cpu_count(&self) -> usize {
        1
    }
    /// The processors' time since start, all together and each (see
    /// `platform::load`).
    fn cpu_times(&self) -> Option<(super::load::CpuTimes, Vec<super::load::CpuTimes>)> {
        None
    }
    /// Process `pid`'s time on the processors: user, kernel (microseconds).
    fn process_times(&self, _pid: u32) -> Option<(u64, u64)> {
        None
    }
    /// The memory: total and free bytes.
    fn memory(&self) -> Option<(u64, u64)> {
        None
    }
    /// The commit limit, the commit charge of all processes and its part
    /// with no memory yet, in bytes (see `platform::load::commit`).
    fn commit(&self) -> Option<(u64, u64, u64)> {
        None
    }
    /// The volume holding `path`: its free and total bytes, and the
    /// bytes of its clusters (what a file takes at the least).
    fn disk_space(&self, _path: &str) -> Option<(u64, u64, u32)> {
        None
    }
    /// The Bluetooth adapter, if the machine has one OTW drives.
    fn bluetooth(&self) -> Option<&dyn super::bluetooth::Bluetooth> {
        None
    }
    /// The Wi-Fi card, if the machine has one OTW drives.
    fn wifi(&self) -> Option<&dyn super::wifi::Wifi> {
        None
    }
    /// A memory barrier on every processor that may run the program's
    /// threads (`FlushProcessWriteBuffers`, see `barrier`): when it
    /// returns, each has made what it wrote before visible, and reads
    /// after it what the caller wrote before. One processor: a fence.
    fn flush_write_buffers(&self) {
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    }
    /// The program's thread `thread` runs on the processors of `mask`
    /// alone from now on (0: on any), see `affinity`.
    fn restrict_thread(&self, _thread: u32, _mask: u64) {}
    /// The caller goes on on a processor its thread may run on.
    fn settle_thread(&self) {}
    /// The processor the caller runs on.
    fn current_processor(&self) -> usize {
        0
    }
}

/// Why a network operation did not succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetError {
    /// Not yet: try again later (no data, no room, not connected yet).
    WouldBlock,
    Refused,
    Reset,
    NotConnected,
    TimedOut,
    Unreachable,
    AddrInUse,
    NotFound,
    Invalid,
}

/// A socket the system keeps.
pub type SocketId = u64;

/// Whether a connection from this address may be made to a listener (the
/// firewall's answer, asked before the connection is made).
pub type NetFilter = alloc::sync::Arc<dyn Fn(core::net::SocketAddr) -> bool + Send + Sync>;

/// TCP/IP as the kernel provides it. Nothing here waits: what is not
/// ready yet is `WouldBlock` (the library waits, see `net`), except
/// `resolve`, which asks the name servers and waits for an answer.
pub trait Network: Send + Sync {
    /// The addresses of a host name.
    fn resolve(&self, host: &str) -> Result<Vec<core::net::IpAddr>, NetError>;
    /// Start connecting a stream; `connected` says when it is done.
    fn tcp_connect(&self, to: core::net::SocketAddr) -> Result<SocketId, NetError>;
    /// Start connecting a stream from local port `from` (a socket bound
    /// before it connects, #1548; port 0: one the system picks).
    fn tcp_connect_from(&self, from: core::net::SocketAddr, to: core::net::SocketAddr) -> Result<SocketId, NetError> {
        let _ = from;
        self.tcp_connect(to)
    }
    /// Whether a connecting stream got through (`WouldBlock` while it is
    /// still on its way).
    fn tcp_connected(&self, socket: SocketId) -> Result<(), NetError>;
    fn tcp_listen(&self, at: core::net::SocketAddr) -> Result<SocketId, NetError>;
    fn tcp_accept(&self, listener: SocketId) -> Result<(SocketId, core::net::SocketAddr), NetError>;
    /// Ask `filter` about each connection from another computer before it
    /// is made (None: take all); one it turns down gets no answer.
    fn tcp_filter(&self, _listener: SocketId, _filter: Option<NetFilter>) {}
    /// Stealth on or off: whether connection requests to closed ports and
    /// datagrams nobody takes go unanswered (the firewall is on).
    fn stealth(&self, _on: bool) {}
    fn udp_bind(&self, at: core::net::SocketAddr) -> Result<SocketId, NetError>;
    /// `tcp_listen`, `share`: other sockets may have the port too, at the
    /// same address or beside it (#1699: WinSock's table of binds let it
    /// through); without, a bind overlapping another is `AddrInUse`.
    fn tcp_listen_shared(&self, at: core::net::SocketAddr, share: bool) -> Result<SocketId, NetError> {
        let _ = share;
        self.tcp_listen(at)
    }
    /// `udp_bind`, `share` as for `tcp_listen_shared`.
    fn udp_bind_shared(&self, at: core::net::SocketAddr, share: bool) -> Result<SocketId, NetError> {
        let _ = share;
        self.udp_bind(at)
    }
    /// Send (to `to`, for a datagram socket not connected).
    fn send(&self, socket: SocketId, data: &[u8], to: Option<core::net::SocketAddr>) -> Result<usize, NetError>;
    /// Receive (0 bytes from a stream: the other end closed it); with
    /// `peek`, the data stays.
    fn recv(&self, socket: SocketId, buffer: &mut [u8], peek: bool) -> Result<(usize, Option<core::net::SocketAddr>), NetError>;
    fn local_addr(&self, socket: SocketId) -> Result<core::net::SocketAddr, NetError>;
    fn peer_addr(&self, socket: SocketId) -> Result<core::net::SocketAddr, NetError>;
    /// A datagram socket's reports of datagrams it sent that found no one
    /// (an ICMP port unreachable, #1697): where each went, oldest first,
    /// those its receives have come to (a receive at one fails with
    /// `Refused`), taken.
    fn udp_reports(&self, _socket: SocketId) -> Vec<core::net::SocketAddr> {
        Vec::new()
    }
    /// Set a datagram socket's peer.
    fn udp_connect(&self, socket: SocketId, to: core::net::SocketAddr) -> Result<(), NetError>;
    /// No more sending.
    fn shutdown(&self, socket: SocketId);
    fn close(&self, socket: SocketId);
    /// Close a stream abortively: what it did not send yet is dropped and
    /// the peer gets a reset (#1649).
    fn abort(&self, socket: SocketId) {
        self.close(socket)
    }
    /// Whether a stream's peer has closed its end (its FIN came), whatever
    /// data before it is still to be read (#1618).
    fn tcp_peer_closed(&self, _socket: SocketId) -> bool {
        false
    }
    /// The network cards and their state.
    fn cards(&self) -> Vec<super::netcard::CardStatus> {
        Vec::new()
    }
    /// Set card `index`'s addresses (at once).
    fn configure(&self, _index: usize, _config: &super::netcard::CardConfig) -> Result<(), NetError> {
        Err(NetError::Invalid)
    }
    /// The computer's name, sent with DHCP requests.
    fn set_host_name(&self, _name: &str) {}
    /// The cards' saved settings have all been applied (`configure`): the
    /// DHCP client, held since the stack started, may now ask for a lease
    /// for a card set to DHCP. A card set by hand never does.
    fn settings_applied(&self) {}
}

struct NoSystem;

impl System for NoSystem {
    fn now_us(&self) -> u64 {
        0
    }
    fn unix_time(&self) -> u64 {
        0
    }
    fn log(&self, _: &str) {}
    fn env(&self, _: &str) -> Option<String> {
        None
    }
    fn sleep_us(&self, _: u64) {}
    fn read_file(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn write_file(&self, _: &str, _: &[u8]) -> bool {
        false
    }
    fn info(&self, _: &str) -> Option<FileInfo> {
        None
    }
    fn list(&self, _: &str) -> Option<Vec<FileInfo>> {
        None
    }
    fn create_dir(&self, _: &str) -> bool {
        false
    }
    fn remove(&self, _: &str) -> bool {
        false
    }
    fn rename(&self, _: &str, _: &str) -> bool {
        false
    }
}

static SYSTEM: core::sync::atomic::AtomicPtr<&'static dyn System> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

/// Install the system's services (once, before using the library).
pub fn set_system(system: &'static dyn System) {
    let boxed: &'static mut &'static dyn System = alloc::boxed::Box::leak(alloc::boxed::Box::new(system));
    SYSTEM.store(boxed, core::sync::atomic::Ordering::SeqCst);
}

/// [`System::spell`] by looking each component up with `info`.
pub fn spell_each(info: impl Fn(&str) -> Option<FileInfo>, directory: &str, components: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut path = String::from(directory.trim_end_matches('/'));
    for component in components {
        path.push('/');
        path.push_str(component);
        let Some(found) = info(&path) else { break };
        path.truncate(path.len() - component.len());
        path.push_str(&found.name);
        names.push(found.name);
        if !found.directory {
            break;
        }
    }
    names
}

pub fn system() -> &'static dyn System {
    let pointer = SYSTEM.load(core::sync::atomic::Ordering::SeqCst);
    if pointer.is_null() {
        &NoSystem
    } else {
        unsafe { *pointer }
    }
}

/// For `print!` and friends.
#[doc(hidden)]
pub fn _print(args: core::fmt::Arguments<'_>) {
    let mut text = String::new();
    let _ = core::fmt::write(&mut text, args);
    system().log(&text);
}

pub mod error {
    pub use core::error::Error;
}

pub mod ffi {
    pub use alloc::ffi::{CString, NulError};
    pub use core::ffi::{c_char, c_int, c_void, CStr};
    pub use super::path::{OsStr, OsString};
}

pub mod collections {
    pub use alloc::collections::*;
    pub use hashbrown::{HashMap, HashSet};
    pub mod hash_map {
        pub use hashbrown::hash_map::*;
    }
    pub mod hash_set {
        pub use hashbrown::hash_set::*;
    }
}

pub mod time {
    pub use core::time::Duration;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Instant(u64);

    impl Instant {
        pub fn now() -> Self {
            Self(super::system().now_us())
        }
        /// The kernel clock's reading (microseconds since it started).
        pub fn micros(&self) -> u64 {
            self.0
        }
        pub fn elapsed(&self) -> Duration {
            Self::now().duration_since(*self)
        }
        pub fn duration_since(&self, earlier: Instant) -> Duration {
            Duration::from_micros(self.0.saturating_sub(earlier.0))
        }
        pub fn saturating_duration_since(&self, earlier: Instant) -> Duration {
            self.duration_since(earlier)
        }
        pub fn checked_duration_since(&self, earlier: Instant) -> Option<Duration> {
            self.0.checked_sub(earlier.0).map(Duration::from_micros)
        }
        pub fn checked_add(&self, duration: Duration) -> Option<Instant> {
            self.0.checked_add(duration.as_micros() as u64).map(Instant)
        }
        pub fn checked_sub(&self, duration: Duration) -> Option<Instant> {
            self.0.checked_sub(duration.as_micros() as u64).map(Instant)
        }
    }

    impl core::ops::Add<Duration> for Instant {
        type Output = Instant;
        fn add(self, d: Duration) -> Instant {
            Instant(self.0 + d.as_micros() as u64)
        }
    }

    impl core::ops::AddAssign<Duration> for Instant {
        fn add_assign(&mut self, d: Duration) {
            self.0 += d.as_micros() as u64;
        }
    }

    impl core::ops::Sub<Duration> for Instant {
        type Output = Instant;
        fn sub(self, d: Duration) -> Instant {
            Instant(self.0.saturating_sub(d.as_micros() as u64))
        }
    }

    impl core::ops::Sub<Instant> for Instant {
        type Output = Duration;
        fn sub(self, other: Instant) -> Duration {
            self.duration_since(other)
        }
    }

    /// A FILETIME (`filetime::Time`): from 1601 on, before 1970 too
    /// (#784).
    pub use crate::filetime::{Time as SystemTime, TimeError as SystemTimeError};

    pub const UNIX_EPOCH: SystemTime = SystemTime::UNIX_EPOCH;
}

pub mod env {
    use super::path::{OsString, PathBuf};
    use alloc::string::String;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum VarError {
        NotPresent,
        NotUnicode(OsString),
    }

    impl core::fmt::Display for VarError {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            write!(f, "environment variable not found")
        }
    }

    pub fn var(name: impl AsRef<str>) -> Result<String, VarError> {
        super::system().env(name.as_ref()).ok_or(VarError::NotPresent)
    }

    pub fn var_os(name: impl AsRef<str>) -> Option<OsString> {
        super::system().env(name.as_ref()).map(OsString::from)
    }

    /// Variables can only be read (the kernel's configuration).
    pub fn set_var(_name: impl AsRef<str>, _value: impl AsRef<str>) {}

    pub fn vars() -> impl Iterator<Item = (String, String)> {
        super::system().vars().into_iter()
    }

    pub fn temp_dir() -> PathBuf {
        PathBuf::from("/tmp")
    }

    pub fn split_paths(value: &OsString) -> impl Iterator<Item = PathBuf> + '_ {
        value.as_str().split(':').filter(|p| !p.is_empty()).map(PathBuf::from)
    }
}

pub mod path;

pub mod fs;
mod fs_told;

pub mod io;

pub mod sync;

pub mod thread;

pub mod process {
    use alloc::string::String;

    pub fn id() -> u32 {
        1
    }

    pub fn exit(code: i32) -> ! {
        panic!("process exit {code}")
    }

    pub struct Stdio;

    impl Stdio {
        pub fn null() -> Self {
            Stdio
        }
        pub fn piped() -> Self {
            Stdio
        }
        pub fn inherit() -> Self {
            Stdio
        }
    }

    /// Host programs: there are none without an operating system.
    pub struct Command;

    impl Command {
        pub fn new(_program: impl AsRef<str>) -> Self {
            Command
        }
        pub fn arg(&mut self, _arg: impl AsRef<str>) -> &mut Self {
            self
        }
        pub fn args<I: IntoIterator<Item = S>, S: AsRef<str>>(&mut self, _args: I) -> &mut Self {
            self
        }
        pub fn stdin(&mut self, _: Stdio) -> &mut Self {
            self
        }
        pub fn stdout(&mut self, _: Stdio) -> &mut Self {
            self
        }
        pub fn stderr(&mut self, _: Stdio) -> &mut Self {
            self
        }
        pub fn status(&mut self) -> super::io::Result<ExitStatus> {
            Err(super::io::Error::from(super::io::ErrorKind::Unsupported))
        }
        pub fn output(&mut self) -> super::io::Result<Output> {
            Err(super::io::Error::from(super::io::ErrorKind::Unsupported))
        }
        pub fn spawn(&mut self) -> super::io::Result<Child> {
            Err(super::io::Error::from(super::io::ErrorKind::Unsupported))
        }
    }

    pub struct Child;

    impl Child {
        pub fn wait(&mut self) -> super::io::Result<ExitStatus> {
            Err(super::io::Error::from(super::io::ErrorKind::Unsupported))
        }
    }

    #[derive(Clone, Copy, Debug)]
    pub struct ExitStatus;

    impl ExitStatus {
        pub fn success(&self) -> bool {
            false
        }
        pub fn code(&self) -> Option<i32> {
            None
        }
    }

    pub struct Output {
        pub status: ExitStatus,
        pub stdout: alloc::vec::Vec<u8>,
        pub stderr: alloc::vec::Vec<u8>,
    }

    #[allow(dead_code)]
    fn _unused(_: String) {}
}

pub mod net;
