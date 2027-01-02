//! What the kernel gives OTW's library (`otw_vm::platform::System`): the
//! clock, the log, configuration, waiting, and files — drive C: (the FAT32
//! partition) at `/C`. What programs write there goes to the disk and is
//! there after a restart; on a disk that cannot be written it is kept in
//! memory on top of the volume instead. Other drives (NTFS volumes, D: on)
//! are at `/D`, `/E`, ...: written to when that is safe, read-only
//! otherwise.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use otw_vm::fat32::{Fat32Entry, Fat32FileSystem};
use otw_vm::filesystem::{FileSystem, FsEntry};
use otw_vm::platform::{filetime, FileInfo, System};
use otw_vm::platform::io::ErrorKind;

use crate::sync::SpinLock;
use crate::{apic, io, log};

pub const DRIVE_C: &str = "/C";

/// OTW's settings (what are environment variables on Linux).
const CONFIGURATION: &[(&str, &str)] = &[
    ("OTW_DRIVE_C", DRIVE_C),
    ("OTW_HOST_CLIPBOARD", "0"),
    ("HOME", "/home"),
    // Functions OTW lacks return 0 (and are named in the log).
    ("OTW_STUB_MISSING", "1"),
    // Firefox: no crash reporter. (Its content processes run in its
    // sandbox, which OTW enforces.)
    ("OTW_ENV_MOZ_CRASHREPORTER_DISABLE", "1"),
    // Qt 6 programs draw their text with DirectWrite (OTW's fonts), not
    // through GDI's TrueType functions, which OTW does not have.
    ("OTW_ENV_QT_QPA_PLATFORM", "windows:fontengine=directwrite"),
];

/// The configuration, and what the kernel was built with in OTW_KERNEL_ENV
/// ("NAME=value,NAME=value": tracing, for one).
fn configuration() -> impl Iterator<Item = (&'static str, &'static str)> {
    let extra = option_env!("OTW_KERNEL_ENV").unwrap_or("");
    extra
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .chain(CONFIGURATION.iter().copied())
}

pub struct Kernel {
    drive: Option<Fat32FileSystem>,
    /// Drives after C: (D:, E:, ...), each with its letter.
    others: Vec<(u8, alloc::boxed::Box<dyn FileSystem>)>,
    boot_unix_time: u64,
    /// Files written since boot (None: deleted), by lower-case path.
    files: SpinLock<BTreeMap<String, Option<(String, Vec<u8>)>>>,
    /// Directories made since boot, by lower-case path.
    directories: SpinLock<BTreeSet<String>>,
}

/// The time (Unix microseconds) when the kernel's clock read 0: the
/// CMOS clock's at boot, moved when the clock is set (Settings, a
/// program's SetSystemTime, the time server).
static CLOCK_BASE_US: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn now_unix_us() -> u64 {
    CLOCK_BASE_US.load(core::sync::atomic::Ordering::Relaxed) + apic::now_us()
}

fn now_unix() -> u64 {
    now_unix_us() / 1_000_000
}

/// Lock-free clock snapshot for `KUSER_SHARED_DATA` updates from timer
/// interrupts and user-mode entries (#2922).
pub fn shared_clock_now() -> otw_vm::kernel::shared_clock::SharedClockValues {
    otw_vm::kernel::shared_clock::SharedClockValues::baremetal_now(
        apic::now_us(),
        CLOCK_BASE_US.load(core::sync::atomic::Ordering::Relaxed),
        otw_vm::win32::clock::cached_bias_100ns(),
    )
}

impl Kernel {
    pub fn new(mut drive: Option<Fat32FileSystem>) -> Self {
        let boot_unix_time = io::rtc_unix_time();
        CLOCK_BASE_US.store((boot_unix_time * 1_000_000).saturating_sub(apic::now_us()), core::sync::atomic::Ordering::Relaxed);
        if let Some(drive) = drive.as_mut() {
            drive.set_clock(now_unix);
            log!("OTW kernel: drive C: {}", if drive.writable() { "written to the disk" } else { "read-only, changes kept in memory" });
        }
        let mut others = Vec::new();
        for ((place, mut fs), letter) in crate::disk::take_found().into_iter().zip(b'D'..=b'Z') {
            fs.set_clock(now_unix);
            log!("OTW kernel: drive {}: {} {:?} ({place}), {}", letter as char, fs.kind(), fs.label(), if fs.writable() { "written to the disk" } else { "read-only" });
            others.push((letter, fs));
        }
        Self {
            drive,
            others,
            boot_unix_time,
            files: SpinLock::new(BTreeMap::new()),
            directories: SpinLock::new(BTreeSet::new()),
        }
    }
}

/// The drives after C: that are not there any more, a bit each (bit 3:
/// D:): hidden while the installer asks whether a file is open on them,
/// and for good once it has closed them to erase their disk (#2275). No
/// path on a hidden drive is found, and the drive is not listed.
static HIDDEN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Hide drive `letter` (D: and on) from every program and the shell, or
/// show it again.
pub fn hide_drive(letter: u8, hidden: bool) {
    let bit = 1u32 << (letter.to_ascii_uppercase().saturating_sub(b'A') & 31);
    if hidden {
        HIDDEN.fetch_or(bit, core::sync::atomic::Ordering::SeqCst);
    } else {
        HIDDEN.fetch_and(!bit, core::sync::atomic::Ordering::SeqCst);
    }
}

fn shown(letter: u8) -> bool {
    HIDDEN.load(core::sync::atomic::Ordering::SeqCst) & 1 << (letter.saturating_sub(b'A') & 31) == 0
}

/// The path within drive C: (`/C/a/b` → `a/b`), or None outside it.
fn on_drive(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let rest = path.strip_prefix(DRIVE_C)?;
    if !(rest.is_empty() || rest.starts_with('/')) {
        return None;
    }
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    Some(parts.join("/"))
}

/// Another drive's file system and the path within it (`/D/a/b` → D:,
/// `a/b`), or None.
fn split_other(path: &str) -> Option<(u8, String)> {
    let path = path.replace('\\', "/");
    let rest = path.strip_prefix('/')?;
    let letter = *rest.as_bytes().first()?;
    if !(b'D'..=b'Z').contains(&letter) || !(rest.len() == 1 || rest.as_bytes()[1] == b'/') {
        return None;
    }
    let parts: Vec<&str> = rest[1..].split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    Some((letter, parts.join("/")))
}

/// The letter of the other drive `path` is on (0: none).
fn letter(path: &str) -> u8 {
    split_other(path).map_or(0, |(letter, _)| letter)
}

/// An entry of another drive as the library sees it: its times FILETIMEs
/// as exact as its file system keeps them (NTFS: 100 ns, #778); a write
/// time not known is `boot` (a FILETIME). The file itself (`FileInfo::file`)
/// is the drive's letter and the file's number on it (NTFS: the MFT
/// record, #1183).
fn file_info(entry: FsEntry, boot: u64, letter: u8) -> FileInfo {
    FileInfo {
        file: entry.file.map(|file| (u64::from(letter), file)),
        links: entry.links,
        name: entry.name,
        directory: entry.directory,
        size: entry.size,
        written: filetime::or(entry.written, boot),
        created: entry.created,
        accessed: entry.accessed,
        short_name: entry.short_name,
        attributes: entry.attributes,
    }
}

/// An entry of drive C: (FAT32) as the library sees it (`file_info`).
fn fat_info(entry: Fat32Entry, boot: u64) -> FileInfo {
    let (created, accessed, written) = entry.file_times();
    FileInfo {
        directory: entry.is_directory(),
        size: entry.size as u64,
        written: filetime::or(written, boot),
        created,
        accessed,
        attributes: u32::from(entry.attributes & otw_vm::fat32::KEPT_ATTRIBUTES),
        name: entry.name,
        short_name: entry.short_name,
        file: None,
        links: 1,
    }
}

fn key(path: &str) -> String {
    path.to_lowercase()
}

fn parent(path: &str) -> &str {
    path.rfind('/').map(|i| &path[..i]).unwrap_or("")
}

fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a failed write to the volume tells the log (not what programs
/// try and expect to fail).
fn note_failure(what: &str, path: &str, error: otw_vm::fat32::Fat32Error) -> bool {
    use otw_vm::fat32::Fat32Error::*;
    if !matches!(error, NotFound(_) | AlreadyExists(_) | DirectoryNotEmpty(_) | IsADirectory(_) | NotADirectory(_) | InvalidName(_) | TimeOutOfRange(_)) {
        log!("OTW kernel: {what} C:/{path}: {error}");
    }
    false
}

impl Kernel {
    /// The file at `path` made to hold `data`: on drive C: the clusters
    /// promised to open files only if it is one's write-back (`promised`,
    /// #1848); other drives and files in memory keep no promise.
    fn write_whole(&self, path: &str, data: &[u8], promised: bool) -> bool {
        if let Some((fs, rest)) = self.other(path) {
            return Self::other_result("writing", path, fs.write_file(&rest, data));
        }
        let Some(path) = on_drive(path) else { return false };
        if let Some(drive) = self.writable_drive() {
            let started = crate::apic::now_us();
            let written = if promised { drive.write_back_file(&path, data) } else { drive.write_file(&path, data) };
            let written = written.map_or_else(|e| note_failure("writing", &path, e), |()| true);
            crate::disk_stats::FILE_WRITES.add(data.len() as u64, crate::apic::now_us() - started);
            return written;
        }
        if path.is_empty() || self.info(&alloc::format!("{DRIVE_C}/{}", parent(&path))).is_none_or(|i| !i.directory) {
            return false;
        }
        self.files.lock().insert(key(&path), Some((name(&path).to_string(), data.to_vec())));
        true
    }

    /// The drive after C: a path is on, and the path within it.
    fn other(&self, path: &str) -> Option<(&dyn FileSystem, String)> {
        let (letter, rest) = split_other(path)?;
        self.others.iter().find(|(l, _)| *l == letter && shown(*l)).map(|(_, fs)| (fs.as_ref(), rest))
    }

    /// A failed change on another drive, for the log (not what programs
    /// try and expect to fail).
    fn other_result(what: &str, path: &str, result: Result<(), otw_vm::filesystem::FsError>) -> bool {
        match result {
            Ok(()) => true,
            Err(error) => {
                if !error.expected() {
                    log!("OTW kernel: {what} {path}: {error}");
                }
                false
            }
        }
    }

    /// Settings about the other drives: where each is, its file system and
    /// label.
    fn drive_settings(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (letter, fs) in self.others.iter().filter(|(letter, _)| shown(*letter)) {
            let l = *letter as char;
            out.push((alloc::format!("OTW_DRIVE_{l}"), alloc::format!("/{l}")));
            out.push((alloc::format!("OTW_DRIVE_{l}_FS"), fs.kind().to_string()));
            out.push((alloc::format!("OTW_DRIVE_{l}_LABEL"), fs.label()));
        }
        out
    }

    /// Drive C: when what is written goes to it.
    fn writable_drive(&self) -> Option<&Fat32FileSystem> {
        self.drive.as_ref().filter(|drive| drive.writable())
    }

    /// The volume's entries in a directory, as file infos.
    fn volume_list(&self, path: &str) -> Option<Vec<FileInfo>> {
        let drive = self.drive.as_ref()?;
        let entries = drive.list(path).ok()?;
        Some(entries.into_iter().filter(|e| e.name != "." && e.name != "..").map(|e| fat_info(e, self.boot_filetime())).collect())
    }

    fn volume_info(&self, path: &str) -> Option<FileInfo> {
        if path.is_empty() {
            return Some(FileInfo { name: String::new(), directory: true, size: 0, written: self.boot_filetime(), ..FileInfo::default() });
        }
        // The entry alone, not its directory listed (#93: a file in
        // IndexedDB's folder of thousands).
        let entry = self.drive.as_ref()?.entry(path).ok()?;
        Some(fat_info(entry, self.boot_filetime()))
    }

    /// When the kernel started, as a FILETIME: the write time of what
    /// says none.
    fn boot_filetime(&self) -> u64 {
        filetime::from_unix_seconds(self.boot_unix_time)
    }

    /// Now, as a FILETIME.
    fn now_filetime(&self) -> u64 {
        filetime::from_unix_us(self.unix_time_us())
    }
}

impl System for Kernel {
    fn now_us(&self) -> u64 {
        apic::now_us()
    }

    fn cpu_count(&self) -> usize {
        apic::cpu_count()
    }

    fn restrict_thread(&self, thread: u32, mask: u64) {
        crate::sched::restrict(thread, mask);
    }

    fn settle_thread(&self) {
        crate::sched::settle();
    }

    fn current_processor(&self) -> usize {
        apic::cpu_index()
    }

    fn flush_write_buffers(&self) {
        crate::paging::flush_write_buffers();
    }

    fn cpu_times(&self) -> Option<(otw_vm::platform::load::CpuTimes, Vec<otw_vm::platform::load::CpuTimes>)> {
        Some(crate::load::cpu_times(apic::cpu_count()))
    }

    fn process_times(&self, pid: u32) -> Option<(u64, u64)> {
        crate::load::process_times(pid)
    }

    fn memory(&self) -> Option<(u64, u64)> {
        let (total, free) = crate::memory();
        Some((total as u64, free as u64))
    }

    fn commit(&self) -> Option<(u64, u64, u64)> {
        Some(crate::runner::commit_charge())
    }

    fn disk_space(&self, path: &str) -> Option<(u64, u64, u32)> {
        // Drive C:'s free clusters (#482); read-only, what it keeps in
        // memory may grow to the memory free.
        on_drive(path)?;
        let drive = self.drive.as_ref()?;
        let cluster = drive.cluster_size();
        let total = drive.cluster_count() as u64 * cluster as u64;
        if !drive.writable() {
            return Some(((crate::memory().1 as u64).min(total), total, cluster));
        }
        let free = drive.free_cluster_count().ok()? as u64 * cluster as u64;
        Some((free, total, cluster))
    }

    fn bluetooth(&self) -> Option<&dyn otw_vm::platform::bluetooth::Bluetooth> {
        Some(&crate::bluetooth::Kernel)
    }

    fn wifi(&self) -> Option<&dyn otw_vm::platform::wifi::Wifi> {
        // No Wi-Fi driver yet (#18): with OTW_WIFI=simulated (the kernel
        // built with OTW_KERNEL_ENV), a radio without hardware, for
        // trying the taskbar's network panel in a VM.
        static SIMULATED: SpinLock<Option<&'static otw_vm::platform::wifi::Simulated>> = SpinLock::new(None);
        if !configuration().any(|(n, v)| n == "OTW_WIFI" && v == "simulated") {
            return None;
        }
        let mut radio = SIMULATED.lock();
        let radio: &'static otw_vm::platform::wifi::Simulated = *radio.get_or_insert_with(|| alloc::boxed::Box::leak(alloc::boxed::Box::new(otw_vm::platform::wifi::Simulated::neighbourhood())));
        Some(radio)
    }

    fn unix_time(&self) -> u64 {
        now_unix()
    }

    fn unix_time_us(&self) -> u64 {
        now_unix_us()
    }

    fn set_unix_time_us(&self, us: u64) -> bool {
        CLOCK_BASE_US.store(us.saturating_sub(apic::now_us()), core::sync::atomic::Ordering::Relaxed);
        io::rtc_set_unix_time(us / 1_000_000);
        crate::log!("OTW kernel: the clock was set");
        true
    }

    fn log(&self, text: &str) {
        let text = text.trim_end_matches('\n');
        if !text.is_empty() {
            log!("{text}");
        }
    }

    fn env(&self, name: &str) -> Option<String> {
        if name.starts_with("OTW_DRIVE_") && !name.starts_with("OTW_DRIVE_C") {
            return self.drive_settings().into_iter().find(|(n, _)| n == name).map(|(_, v)| v);
        }
        configuration().find(|(n, _)| *n == name).map(|(_, v)| v.to_string())
    }

    fn vars(&self) -> Vec<(String, String)> {
        configuration().map(|(n, v)| (n.to_string(), v.to_string())).chain(self.drive_settings()).collect()
    }

    fn sleep_us(&self, us: u64) {
        crate::sched::sleep_us(us);
    }

    fn yield_now(&self) {
        crate::sched::yield_now();
    }

    fn note_lock(&self, taken: bool) {
        crate::sched::note_lock(taken);
    }

    fn wait_on(&self, word: &core::sync::atomic::AtomicU32, expected: u32, timeout_us: u64) {
        crate::sched::wait_on(word, expected, timeout_us);
        // A thread of a process given up meanwhile stops here rather than
        // wait again for what may never come (#371).
        crate::runner::after_wait();
    }

    fn tag(&self, name: &'static str) -> usize {
        if !crate::profile::on() {
            return 0;
        }
        let task = crate::sched::current();
        core::mem::replace(&mut task.tag, crate::profile::tag(name))
    }

    fn page_in(&self, on: bool) -> bool {
        core::mem::replace(&mut crate::sched::current().paging, on)
    }

    fn untag(&self, previous: usize) {
        if crate::profile::on() {
            crate::sched::current().tag = previous;
        }
    }

    fn wake(&self, word: &core::sync::atomic::AtomicU32, all: bool) {
        crate::sched::wake(word, all);
    }

    fn thread_id(&self) -> u64 {
        crate::sched::current_id()
    }

    fn spawn(&self, f: alloc::boxed::Box<dyn FnOnce() + Send + 'static>) -> bool {
        crate::sched::spawn(f);
        true
    }

    fn network(&self) -> Option<&dyn otw_vm::platform::Network> {
        crate::net::available().then_some(&crate::net::Net as &dyn otw_vm::platform::Network)
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        if let Some((fs, rest)) = self.other(path) {
            return fs.read_file(&rest).ok();
        }
        let path = on_drive(path)?;
        if let Some(entry) = self.files.lock().get(&key(&path)) {
            return entry.as_ref().map(|(_, data)| data.clone());
        }
        let started = crate::apic::now_us();
        let data = self.drive.as_ref()?.read_file(&path).ok()?;
        crate::disk_stats::FILE_READS.add(data.len() as u64, crate::apic::now_us() - started);
        Some(data)
    }

    fn read_file_at(&self, path: &str, offset: u64, buffer: &mut [u8]) -> Option<usize> {
        if let Some((fs, rest)) = self.other(path) {
            return fs.read_file_at(&rest, offset, buffer).ok();
        }
        let path = on_drive(path)?;
        if let Some(entry) = self.files.lock().get(&key(&path)) {
            let (_, data) = entry.as_ref()?;
            let start = offset.min(data.len() as u64) as usize;
            let n = buffer.len().min(data.len() - start);
            buffer[..n].copy_from_slice(&data[start..start + n]);
            return Some(n);
        }
        let started = crate::apic::now_us();
        // Filling mapped pages (#1973): where the touches are, no further.
        let drive = self.drive.as_ref()?;
        let n = if crate::sched::current().paging { drive.read_paging_at(&path, offset, buffer) } else { drive.read_at(&path, offset, buffer) }.ok()?;
        crate::disk_stats::PART_READS.add(n as u64, crate::apic::now_us() - started);
        Some(n)
    }

    fn write_file(&self, path: &str, data: &[u8]) -> bool {
        self.write_whole(path, data, false)
    }

    fn write_back_file(&self, path: &str, data: &[u8]) -> bool {
        self.write_whole(path, data, true)
    }

    fn write_file_parts(&self, path: &str, size: u64, parts: &[(u64, &[u8])]) -> bool {
        // Drive C: changes the file where it is (#1806).
        if let (Some(drive), Some(rest)) = (self.writable_drive(), on_drive(path)) {
            let started = crate::apic::now_us();
            let written = drive.write_parts(&rest, size, parts).map_or_else(|e| note_failure("writing", &rest, e), |()| true);
            let bytes = parts.iter().map(|(_, part)| part.len() as u64).sum();
            crate::disk_stats::PART_WRITES.add(bytes, crate::apic::now_us() - started);
            return written;
        }
        // Elsewhere (another drive, files kept in memory): read, changed
        // and written whole.
        let Some(mut data) = self.read_file(path) else { return false };
        otw_vm::platform::file_pages::patch(&mut data, size, parts) && self.write_file(path, &data)
    }

    /// Drive C:'s free clusters and FAT32's 4 GiB (#1828); files in memory
    /// and other drives take what they are given.
    fn can_hold(&self, path: &str, there: u64, size: u64) -> bool {
        match (self.writable_drive(), on_drive(path)) {
            (Some(drive), Some(_)) => drive.can_grow(there, size).unwrap_or(true),
            _ => true,
        }
    }

    /// Drive C:'s free clusters, promised (#1834); files in memory and
    /// other drives keep no promise. (A FAT that cannot be read: said yes,
    /// as the write-back would fail all the same.)
    fn promise(&self, path: &str, from: u64, to: u64) -> Option<u64> {
        match (self.writable_drive(), on_drive(path)) {
            (Some(drive), Some(_)) => drive.promise(from, to).unwrap_or(Some(to)),
            _ => Some(u64::MAX),
        }
    }

    fn unpromise(&self, path: &str, from: u64, to: u64) {
        if let (Some(drive), Some(_)) = (self.writable_drive(), on_drive(path)) {
            drive.unpromise(from, to);
        }
    }

    /// Drive C:'s disk cache flushed (#1833); files in memory and the
    /// other drives (written to as they are changed) have nothing held.
    fn sync_drive(&self, path: &str) -> bool {
        match (self.writable_drive(), on_drive(path)) {
            (Some(drive), Some(rest)) => drive.sync().map_or_else(|e| note_failure("flushing", &rest, e), |()| true),
            _ => true,
        }
    }

    fn info(&self, path: &str) -> Option<FileInfo> {
        if let Some((fs, rest)) = self.other(path) {
            return fs.info(&rest).ok().map(|e| file_info(e, self.boot_filetime(), letter(path)));
        }
        let path = on_drive(path)?;
        if let Some(entry) = self.files.lock().get(&key(&path)) {
            return entry.as_ref().map(|(name, data)| FileInfo {
                name: name.clone(),
                directory: false,
                size: data.len() as u64,
                written: self.now_filetime(),
                ..FileInfo::default()
            });
        }
        if self.directories.lock().contains(&key(&path)) {
            return Some(FileInfo { name: name(&path).to_string(), directory: true, size: 0, written: self.now_filetime(), ..FileInfo::default() });
        }
        self.volume_info(&path)
    }

    /// Another drive whose file system has hard links (NTFS); drive C:
    /// (FAT32) has none.
    fn tells_files_apart(&self, path: &str) -> bool {
        self.other(path).is_some_and(|(fs, _)| fs.hard_links())
    }

    /// The file's drive (its letter, `file_info`) finds it a name by its
    /// number there (#1240).
    fn name_of(&self, (volume, file): (u64, u64)) -> Option<String> {
        let letter = u8::try_from(volume).ok()?;
        let (_, fs) = self.others.iter().find(|(l, _)| *l == letter && shown(*l))?;
        Some(alloc::format!("/{}{}", letter as char, fs.name_of(file)?))
    }

    fn list(&self, path: &str) -> Option<Vec<FileInfo>> {
        if let Some((fs, rest)) = self.other(path) {
            return fs.list(&rest).ok().map(|entries| entries.into_iter().map(|e| file_info(e, self.boot_filetime(), letter(path))).collect());
        }
        let path = on_drive(path)?;
        let k = key(&path);
        let made = self.directories.lock().contains(&k);
        let mut entries = match self.volume_list(&path) {
            Some(entries) => entries,
            None if made => Vec::new(),
            None => return None,
        };
        let prefix = if k.is_empty() { String::new() } else { alloc::format!("{k}/") };
        let direct = |p: &String| p.starts_with(&prefix) && !p[prefix.len()..].contains('/') && p.len() > prefix.len();
        for (p, entry) in self.files.lock().iter().filter(|(p, _)| direct(p)) {
            let short = &p[prefix.len()..];
            entries.retain(|e| !e.name.eq_ignore_ascii_case(short));
            if let Some((name, data)) = entry {
                entries.push(FileInfo { name: name.clone(), directory: false, size: data.len() as u64, written: self.now_filetime(), ..FileInfo::default() });
            }
        }
        for p in self.directories.lock().iter().filter(|p| direct(p)) {
            let short = &p[prefix.len()..];
            if !entries.iter().any(|e| e.name.eq_ignore_ascii_case(short)) {
                entries.push(FileInfo { name: short.to_string(), directory: true, size: 0, written: self.now_filetime(), ..FileInfo::default() });
            }
        }
        Some(entries)
    }

    fn spell(&self, directory: &str, components: &[&str]) -> Vec<String> {
        // Drive C: in one walk down (#93); elsewhere, a lookup a component.
        if let (Some(drive), Some(path)) = (self.writable_drive(), on_drive(directory)) {
            return drive.spell(&path, components);
        }
        otw_vm::platform::spell_each(|path| self.info(path), directory, components)
    }

    fn create_dir(&self, path: &str) -> bool {
        if let Some((fs, rest)) = self.other(path) {
            return Self::other_result("making directory", path, fs.create_dir(&rest));
        }
        let Some(path) = on_drive(path) else { return false };
        if let Some(drive) = self.writable_drive() {
            return drive.create_dir(&path).map_or_else(|e| note_failure("making directory", &path, e), |()| true);
        }
        if self.info(&alloc::format!("{DRIVE_C}/{path}")).is_some() {
            return false;
        }
        self.directories.lock().insert(key(&path));
        true
    }

    fn remove(&self, path: &str) -> bool {
        if let Some((fs, rest)) = self.other(path) {
            return Self::other_result("removing", path, fs.remove(&rest));
        }
        let Some(drive_path) = on_drive(path) else { return false };
        if let Some(drive) = self.writable_drive() {
            return drive.remove(&drive_path).map_or_else(|e| note_failure("removing", &drive_path, e), |()| true);
        }
        let Some(info) = self.info(path) else { return false };
        if info.directory {
            self.directories.lock().remove(&key(&drive_path));
        } else {
            self.files.lock().insert(key(&drive_path), None);
        }
        true
    }

    fn set_times(&self, path: &str, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> Result<(), ErrorKind> {
        // (A time the drive keeps none of, as a FAT drive refuses one
        // before 1980: ERROR_INVALID_PARAMETER, #784.)
        let why = |invalid: bool| if invalid { ErrorKind::InvalidInput } else { ErrorKind::Unsupported };
        if let Some((fs, rest)) = self.other(path) {
            let result = fs.set_times(&rest, created, accessed, written);
            let invalid = result.as_ref().is_err_and(|e| e.kind == otw_vm::filesystem::FsErrorKind::InvalidParameter);
            return Self::other_result("setting times of", path, result).then_some(()).ok_or(why(invalid));
        }
        let Some(path) = on_drive(path) else { return Err(ErrorKind::Unsupported) };
        // (Files kept in memory over a drive that cannot be written keep
        // no times.)
        match self.writable_drive() {
            Some(drive) => drive.set_times(&path, created, accessed, written).map_err(|e| {
                let invalid = matches!(e, otw_vm::fat32::Fat32Error::TimeOutOfRange(_));
                note_failure("setting times of", &path, e);
                why(invalid)
            }),
            None => Err(ErrorKind::Unsupported),
        }
    }

    fn set_attributes(&self, path: &str, attributes: u32) -> bool {
        if let Some((fs, rest)) = self.other(path) {
            return Self::other_result("setting attributes of", path, fs.set_attributes(&rest, attributes));
        }
        let Some(path) = on_drive(path) else { return false };
        // (Files kept in memory over a drive that cannot be written keep
        // no attributes.)
        match self.writable_drive() {
            Some(drive) => drive.set_attributes(&path, attributes as u8).map_or_else(|e| note_failure("setting attributes of", &path, e), |()| true),
            None => false,
        }
    }

    /// A hard link on another drive whose file system has them (NTFS,
    /// #1657); drive C: (FAT32, or files kept in memory) has none, and
    /// none goes between drives.
    fn hard_link(&self, from: &str, to: &str) -> Result<(), ErrorKind> {
        match (split_other(from), split_other(to)) {
            (Some((a, _)), Some((b, _))) if a == b => {
                let (Some((fs, from_rest)), Some((_, to_rest))) = (self.other(from), self.other(to)) else { return Err(ErrorKind::NotFound) };
                fs.hard_link(&from_rest, &to_rest).map_err(|error| {
                    use otw_vm::filesystem::FsErrorKind as K;
                    let kind = match error.kind {
                        K::Unsupported => ErrorKind::Unsupported,
                        K::AlreadyExists => ErrorKind::AlreadyExists,
                        K::NotFound | K::NotADirectory => ErrorKind::NotFound,
                        K::IsADirectory | K::ReadOnly => ErrorKind::PermissionDenied,
                        _ => ErrorKind::Other,
                    };
                    Self::other_result("linking", from, Err(error));
                    kind
                })
            }
            (None, None) => Err(ErrorKind::Unsupported),
            _ => Err(ErrorKind::Other),
        }
    }

    fn rename(&self, from: &str, to: &str) -> bool {
        match (split_other(from), split_other(to)) {
            (Some((a, _)), Some((b, _))) if a == b => {
                let (Some((fs, from_rest)), Some((_, to_rest))) = (self.other(from), self.other(to)) else { return false };
                return Self::other_result("renaming", from, fs.rename(&from_rest, &to_rest));
            }
            // Between drives: copied, then removed.
            (None, None) => {}
            _ => {
                let Some(data) = self.read_file(from) else { return false };
                return self.write_file(to, &data) && self.remove(from);
            }
        }
        if let Some(drive) = self.writable_drive() {
            let (Some(from), Some(to)) = (on_drive(from), on_drive(to)) else { return false };
            return drive.rename(&from, &to).map_or_else(|e| note_failure("renaming", &from, e), |()| true);
        }
        let Some(data) = self.read_file(from) else { return false };
        self.write_file(to, &data) && self.remove(from)
    }
}
