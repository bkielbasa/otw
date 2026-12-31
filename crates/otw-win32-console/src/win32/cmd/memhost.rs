//! A [`Host`] in memory, for the tests: a file system of nodes by path,
//! a console whose input is queued text and whose output is collected,
//! pipes, and programs that are Rust closures run when they are started.
//!
//! Reading an empty pipe whose writing end is still open would block
//! forever on a real system; here it panics, so a test catches the
//! interpreter doing things in the wrong order. A pipe holds 4096 bytes,
//! as CreatePipe(0)'s on Windows, and the same goes for writes ([`procs`]):
//! the interpreter itself writing more than that into a pipe panics (no
//! reader can run meanwhile), and a started program that did is "still
//! blocked" until enough is read, so waiting for it before that panics.
//! `cmd.exe` is an interpreter of its own over this host ([`CMD_EXE`],
//! with `ComSpec` pointing at it), as Windows' cmd starts for a pipe.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use super::host::{attr, DirEntry, Error, Handle, Host, Metadata, OpenInfo, OpenMode, Process, StartInfo, Stamp, Volume};
use super::path;

mod procs;
pub use procs::{CMD_EXE, PIPE_SIZE};

/// A file or a directory.
#[derive(Clone, Debug)]
pub struct FsNode {
    /// The full path, in the case it was made with.
    pub name: String,
    pub dir: bool,
    pub data: Vec<u8>,
    pub attributes: u32,
    pub modified: Stamp,
}

/// A program: gets its run, returns its exit code.
pub type Program = Rc<dyn Fn(&mut ProgramRun) -> u32>;

/// A started program, as it runs.
pub struct ProgramRun<'a> {
    pub host: &'a mut MemoryHost,
    pub command_line: String,
    pub directory: String,
    pub environment: Vec<(String, String)>,
    pub stdin: Handle,
    pub stdout: Handle,
    pub stderr: Handle,
}

impl ProgramRun<'_> {
    /// Everything on its standard input.
    pub fn read_stdin(&mut self) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 256];
        while let Ok(n) = self.host.read(self.stdin, &mut buf) {
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    pub fn print(&mut self, text: &str) {
        let _ = self.host.write(self.stdout, text.as_bytes());
    }

    pub fn eprint(&mut self, text: &str) {
        let _ = self.host.write(self.stderr, text.as_bytes());
    }

    /// A variable of its environment.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.environment.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// What the shell was asked to open (a document, folder or URL).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub file: String,
    pub parameters: String,
    pub directory: String,
}

/// What a program was started with.
#[derive(Clone, Debug)]
pub struct Started {
    pub program: String,
    pub command_line: String,
    pub directory: String,
    pub new_console: bool,
    pub title: Option<String>,
}

#[derive(Clone, Debug)]
enum Stream {
    ConsoleIn,
    ConsoleOut,
    ConsoleErr,
    Null,
    File { key: String, pos: usize },
    PipeRead(u64),
    PipeWrite(u64),
}

#[derive(Default)]
struct Pipe {
    data: VecDeque<u8>,
    writers: usize,
    readers: usize,
    /// How deep among the running programs the one that made it is (0:
    /// the interpreter itself): its reader, procs.rs.
    owner: usize,
}

pub struct MemoryHost {
    pub nodes: BTreeMap<String, FsNode>,
    pub env: Vec<(String, String)>,
    pub cwd: String,
    /// What the console will read.
    pub input: VecDeque<u8>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Both, in the order written.
    pub console: Vec<u8>,
    pub programs: BTreeMap<String, Program>,
    pub started: Vec<Started>,
    /// What the shell opened, as ShellExecuteEx would.
    pub opened: Vec<Opened>,
    /// The documents and URLs the shell opens, by extension (`.txt`) or
    /// scheme (`https`): the exit code of the program that opens them.
    pub associations: BTreeMap<String, u32>,
    pub title: String,
    pub cleared: usize,
    pub now: Stamp,
    pub volume: Option<Volume>,
    /// Where the interpreter said its current directory is.
    pub reported_cwd: Option<String>,
    /// The network shares there are (lower-case `\\server\share`) and
    /// what is in them: a path in the share, and the content of a file
    /// (`None` for a directory).
    pub shares: BTreeMap<String, Vec<(String, Option<Vec<u8>>)>>,
    /// The shares mapped to drives now.
    pub mapped: BTreeMap<char, String>,
    /// The connections to shares with no drive (`net use \\server\share`).
    pub deviceless: Vec<String>,
    /// Ctrl+C presses still to report to the interpreter.
    pub interrupts: usize,
    /// Ctrl+C is pressed during the next wait (for a key, or a sleep).
    pub ctrl_c_in_wait: bool,
    /// The milliseconds the interpreter waited, in each wait.
    pub slept: Vec<u32>,
    /// The console window's size.
    pub window: (usize, usize),
    /// Symbolic links can be made (else ERROR_NOT_SUPPORTED, as OTW's
    /// file layer refuses them).
    pub links: bool,
    /// The interpreter runs as an elevated administrator.
    pub elevated: bool,
    /// Programs the launcher refuses to start, and why (CreateProcess's
    /// error): a program that needs elevation, say.
    refused: BTreeMap<String, Error>,
    streams: BTreeMap<u64, Stream>,
    pipes: BTreeMap<u64, Pipe>,
    exits: BTreeMap<u64, u32>,
    next: u64,
    /// The programs running now (one started by another inside it),
    /// innermost last: their streams, environment and directory.
    procs: Vec<procs::ProcView>,
    /// The pipes each ended program wrote more into than they hold.
    overfilled: BTreeMap<u64, Vec<u64>>,
}

/// The 8.3 name NTFS would give a name that is not one itself:
/// `LONGFI~1.TXT`; none for a name that already fits.
fn short_name(name: &str) -> Option<String> {
    let (stem, ext) = path::split_ext(name);
    let ext = ext.strip_prefix('.').unwrap_or(ext);
    let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "_-$~!#%&'()@^{}".contains(c));
    if stem.len() <= 8 && ext.len() <= 3 && plain(stem) && plain(ext) && !stem.is_empty() {
        return None;
    }
    let letters: String = stem.chars().filter(|c| plain(&c.to_string())).take(6).collect::<String>().to_uppercase();
    let ext: String = ext.chars().filter(|c| plain(&c.to_string())).take(3).collect::<String>().to_uppercase();
    Some(if ext.is_empty() { format!("{letters}~1") } else { format!("{letters}~1.{ext}") })
}

fn key(path: &str) -> String {
    path.to_lowercase()
}

impl Default for MemoryHost {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryHost {
    /// Drive C: with `C:\Windows\System32`, a PATH to it, and an empty
    /// console.
    pub fn new() -> Self {
        let mut host = MemoryHost {
            nodes: BTreeMap::new(),
            env: vec![
                ("PATH".into(), "C:\\Windows\\System32;C:\\Windows".into()),
                ("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into()),
                ("COMPUTERNAME".into(), "OTWBOX".into()),
                ("USERNAME".into(), "User".into()),
                ("SystemRoot".into(), "C:\\Windows".into()),
            ],
            cwd: "C:\\".into(),
            input: VecDeque::new(),
            stdout: Vec::new(),
            stderr: Vec::new(),
            console: Vec::new(),
            programs: BTreeMap::new(),
            started: Vec::new(),
            opened: Vec::new(),
            associations: BTreeMap::new(),
            title: String::new(),
            cleared: 0,
            now: Stamp { year: 2026, month: 11, day: 30, hour: 10, minute: 15, second: 30, centisecond: 45 },
            volume: Some(Volume { label: "OTW".into(), serial: 0x1234_ABCD, free_bytes: 1_000_000 }),
            reported_cwd: None,
            shares: BTreeMap::new(),
            mapped: BTreeMap::new(),
            deviceless: Vec::new(),
            interrupts: 0,
            ctrl_c_in_wait: false,
            slept: Vec::new(),
            window: (80, 25),
            links: true,
            elevated: true,
            refused: BTreeMap::new(),
            streams: BTreeMap::new(),
            pipes: BTreeMap::new(),
            exits: BTreeMap::new(),
            next: 10,
            procs: Vec::new(),
            overfilled: BTreeMap::new(),
        };
        host.streams.insert(1, Stream::ConsoleIn);
        host.streams.insert(2, Stream::ConsoleOut);
        host.streams.insert(3, Stream::ConsoleErr);
        host.mkdir("C:\\");
        host.mkdir("C:\\Windows\\System32");
        host.install_cmd(procs::CMD_EXE);
        host
    }

    /// A new name `link` for `node`: ERROR_ALREADY_EXISTS when the name
    /// is taken, ERROR_PATH_NOT_FOUND when its folder is not there.
    fn new_link(&mut self, link: &str, node: FsNode) -> Result<(), Error> {
        if self.nodes.contains_key(&key(link)) {
            return Err(Error::system(183));
        }
        if !self.parent_is_dir(link) {
            return Err(Error::system(3));
        }
        self.nodes.insert(key(link), node);
        Ok(())
    }

    /// Make a directory and those it is in.
    pub fn mkdir(&mut self, full: &str) {
        let full = path::normalize(full);
        if !path::is_root(&full) {
            self.mkdir(&path::parent(&full));
        }
        let now = self.now;
        self.nodes.entry(key(&full)).or_insert(FsNode {
            name: full.clone(),
            dir: true,
            data: Vec::new(),
            attributes: attr::DIRECTORY,
            modified: now,
        });
    }

    /// Make a file (and its directories) with this content.
    pub fn file(&mut self, full: &str, content: &str) {
        self.file_bytes(full, content.as_bytes());
    }

    pub fn file_bytes(&mut self, full: &str, content: &[u8]) {
        let full = path::normalize(full);
        self.mkdir(&path::parent(&full));
        let now = self.now;
        self.nodes.insert(
            key(&full),
            FsNode { name: full, dir: false, data: content.to_vec(), attributes: attr::ARCHIVE, modified: now },
        );
    }

    /// A file in a network share (which `pushd` maps to a drive).
    pub fn share_file(&mut self, share: &str, relative: &str, content: &str) {
        self.shares.entry(share.to_lowercase()).or_default().push((relative.to_string(), Some(content.as_bytes().to_vec())));
    }

    /// An empty network share.
    pub fn share(&mut self, share: &str) {
        self.shares.entry(share.to_lowercase()).or_default();
    }

    /// Install a program at a path.
    pub fn program(&mut self, full: &str, run: impl Fn(&mut ProgramRun) -> u32 + 'static) {
        self.file(full, "MZ");
        self.programs.insert(key(full), Rc::new(run));
    }

    /// Install a program the launcher refuses to start with `error`
    /// (CreateProcess failing, as for a program whose manifest asks for
    /// elevation from an unelevated prompt: 740).
    pub fn refuse(&mut self, full: &str, error: Error) {
        self.file(full, "MZ");
        self.refused.insert(key(full), error);
    }

    /// A file's content, when it exists.
    pub fn read_file(&self, full: &str) -> Option<String> {
        self.nodes.get(&key(full)).filter(|n| !n.dir).map(|n| String::from_utf8_lossy(&n.data).into_owned())
    }

    pub fn exists(&self, full: &str) -> bool {
        self.nodes.contains_key(&key(full))
    }

    /// Queue console input.
    pub fn type_input(&mut self, text: &str) {
        self.input.extend(text.as_bytes());
    }

    pub fn out(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn err(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    pub fn screen(&self) -> String {
        String::from_utf8_lossy(&self.console).into_owned()
    }

    pub fn clear_output(&mut self) {
        self.stdout.clear();
        self.stderr.clear();
        self.console.clear();
    }

    /// A wait begins: the Ctrl+C [`Self::ctrl_c_in_wait`] asked for comes.
    fn wait_begins(&mut self) {
        if core::mem::take(&mut self.ctrl_c_in_wait) {
            self.interrupts += 1;
        }
    }

    fn add_stream(&mut self, stream: Stream) -> Handle {
        self.next += 1;
        self.streams.insert(self.next, stream);
        Handle(self.next)
    }

    fn parent_is_dir(&self, full: &str) -> bool {
        self.nodes.get(&key(&path::parent(full))).is_some_and(|n| n.dir)
    }

    fn meta_of(node: &FsNode) -> Metadata {
        Metadata { attributes: node.attributes, size: node.data.len() as u64, modified: node.modified }
    }

    /// The writing ends of pipes among a program's handles: held while it
    /// runs.
    fn pipe_writers(&self, handles: &[Handle]) -> Vec<u64> {
        handles
            .iter()
            .filter_map(|h| match self.streams.get(&h.0) {
                Some(Stream::PipeWrite(id)) => Some(*id),
                _ => None,
            })
            .collect()
    }
}

impl Host for MemoryHost {
    fn environment(&mut self) -> Vec<(String, String)> {
        match self.procs.last() {
            Some(proc) => proc.environment.clone(),
            None => self.env.clone(),
        }
    }

    fn current_directory(&mut self) -> String {
        match self.procs.last() {
            Some(proc) => proc.directory.clone(),
            None => self.cwd.clone(),
        }
    }

    fn current_directory_changed(&mut self, path: &str) {
        match self.procs.last_mut() {
            Some(proc) => proc.directory = path.to_string(),
            None => self.reported_cwd = Some(path.to_string()),
        }
    }

    fn now(&mut self) -> Stamp {
        self.now
    }

    fn metadata(&mut self, full: &str) -> Result<Metadata, Error> {
        match self.nodes.get(&key(full)) {
            Some(node) => Ok(Self::meta_of(node)),
            None if self.parent_is_dir(full) => Err(Error::FileNotFound),
            None => Err(Error::PathNotFound),
        }
    }

    fn list_dir(&mut self, full: &str) -> Result<Vec<DirEntry>, Error> {
        let dir = key(&path::normalize(full));
        if !self.nodes.get(&dir).is_some_and(|n| n.dir) {
            return Err(Error::PathNotFound);
        }
        Ok(self
            .nodes
            .iter()
            .filter(|(k, _)| **k != dir && key(&path::parent(k)) == dir)
            .map(|(_, node)| DirEntry {
                name: path::file_name(&node.name).to_string(),
                short_name: short_name(path::file_name(&node.name)),
                meta: Self::meta_of(node),
            })
            .collect())
    }

    fn create_dir(&mut self, full: &str) -> Result<(), Error> {
        if self.nodes.contains_key(&key(full)) {
            return Err(Error::AlreadyExists);
        }
        if !self.parent_is_dir(full) {
            return Err(Error::PathNotFound);
        }
        self.mkdir(full);
        Ok(())
    }

    fn remove_dir(&mut self, full: &str) -> Result<(), Error> {
        let k = key(full);
        match self.nodes.get(&k) {
            Some(node) if node.dir => {}
            Some(_) => return Err(Error::InvalidName),
            None => return Err(Error::FileNotFound),
        }
        if self.nodes.keys().any(|other| *other != k && key(&path::parent(other)) == k) {
            return Err(Error::DirNotEmpty);
        }
        self.nodes.remove(&k);
        Ok(())
    }

    fn remove_file(&mut self, full: &str) -> Result<(), Error> {
        let k = key(full);
        match self.nodes.get(&k) {
            Some(node) if node.dir => Err(Error::AccessDenied),
            Some(node) if node.attributes & attr::READONLY != 0 => Err(Error::AccessDenied),
            Some(_) => {
                self.nodes.remove(&k);
                Ok(())
            }
            None => Err(Error::FileNotFound),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let (from_key, to_key) = (key(from), key(to));
        if !self.nodes.contains_key(&from_key) {
            return Err(Error::FileNotFound);
        }
        if from_key != to_key && self.nodes.contains_key(&to_key) {
            return Err(Error::AlreadyExists);
        }
        if !self.parent_is_dir(to) {
            return Err(Error::PathNotFound);
        }
        let moving: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| **k == from_key || k.starts_with(&format!("{from_key}\\")))
            .cloned()
            .collect();
        for old in moving {
            if let Some(mut node) = self.nodes.remove(&old) {
                node.name = format!("{to}{}", &node.name[from.len()..]);
                self.nodes.insert(key(&node.name), node);
            }
        }
        Ok(())
    }

    /// A copy of the file stands in for the second name.
    fn hard_link(&mut self, link: &str, target: &str) -> Result<(), Error> {
        let node = match self.nodes.get(&key(target)) {
            Some(node) if !node.dir => node.clone(),
            Some(_) => return Err(Error::system(5)),
            None if self.parent_is_dir(target) => return Err(Error::system(2)),
            None => return Err(Error::system(3)),
        };
        self.new_link(link, FsNode { name: link.to_string(), ..node })
    }

    /// A node with FILE_ATTRIBUTE_REPARSE_POINT and the target as its data.
    fn symbolic_link(&mut self, link: &str, target: &str, directory: bool) -> Result<(), Error> {
        if !self.links {
            return Err(Error::system(50));
        }
        let node = FsNode { name: link.to_string(), dir: directory, data: target.as_bytes().to_vec(), attributes: attr::REPARSE_POINT, modified: self.now };
        self.new_link(link, node)
    }

    fn junction(&mut self, link: &str, target: &str) -> Result<(), Error> {
        let node = FsNode { name: link.to_string(), dir: true, data: target.as_bytes().to_vec(), attributes: attr::REPARSE_POINT, modified: self.now };
        self.new_link(link, node)
    }

    fn elevated(&mut self) -> bool {
        self.elevated
    }

    fn copy_file(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let node = match self.nodes.get(&key(from)) {
            Some(node) if !node.dir => node.clone(),
            Some(_) => return Err(Error::AccessDenied),
            None => return Err(Error::FileNotFound),
        };
        if !self.parent_is_dir(to) {
            return Err(Error::PathNotFound);
        }
        if self.nodes.get(&key(to)).is_some_and(|n| n.dir) {
            return Err(Error::AccessDenied);
        }
        self.nodes.insert(key(to), FsNode { name: to.to_string(), ..node });
        Ok(())
    }

    fn set_attributes(&mut self, full: &str, attributes: u32) -> Result<(), Error> {
        let node = self.nodes.get_mut(&key(full)).ok_or(Error::FileNotFound)?;
        let kept = if node.dir { attr::DIRECTORY } else { 0 };
        node.attributes = attributes | kept;
        Ok(())
    }

    fn owner(&mut self, _full: &str) -> Option<String> {
        None
    }

    fn console_size(&mut self) -> (usize, usize) {
        self.window
    }

    fn interrupted(&mut self) -> bool {
        let pressed = self.interrupts > 0;
        self.interrupts = self.interrupts.saturating_sub(1);
        pressed
    }

    fn read_key(&mut self, handle: Handle) -> Option<char> {
        self.wait_begins();
        if self.interrupts > 0 {
            return None;
        }
        let line = self.read_line(handle).ok()??;
        Some(line.chars().next().unwrap_or('\r'))
    }

    fn wait_key(&mut self, handle: Handle) {
        self.wait_begins();
        if self.interrupts == 0 {
            let _ = self.read_line(handle);
        }
    }

    fn sleep(&mut self, ms: u32) {
        self.wait_begins();
        self.slept.push(ms);
    }

    /// A line queued as console input is a key press: its first character
    /// (Enter for an empty line); with none queued the time runs out.
    fn read_key_timeout(&mut self, _handle: Handle, ms: u32) -> Option<char> {
        // A Ctrl+C to come ends the wait (and is left for `interrupted`),
        // as with the real console.
        self.wait_begins();
        if self.interrupts > 0 {
            return None;
        }
        if self.input.is_empty() {
            self.slept.push(ms);
            return None;
        }
        let mut line = Vec::new();
        while let Some(byte) = self.input.pop_front() {
            if byte == b'\n' {
                break;
            }
            line.push(byte);
        }
        let text = String::from_utf8_lossy(&line).into_owned();
        Some(text.chars().next().filter(|c| *c != '\r').unwrap_or('\r'))
    }

    fn free_drive(&mut self) -> Option<char> {
        ('D'..='Z').rev().find(|c| !self.nodes.contains_key(&key(&format!("{c}:\\"))) && !self.mapped.contains_key(c))
    }

    fn add_connection(&mut self, local: Option<char>, remote: &str, _user: Option<&str>, _password: Option<&str>) -> Result<(), Error> {
        let remote = remote.trim_end_matches('\\').to_lowercase();
        let (share, below) = match remote.get(2..).map(|r| r.splitn(3, '\\').collect::<Vec<_>>()) {
            Some(parts) if remote.starts_with("\\\\") && parts.len() >= 2 && !parts[1].is_empty() => (format!("\\\\{}\\{}", parts[0], parts[1]), parts.get(2).map(|p| p.to_string()).unwrap_or_default()),
            _ => return Err(Error::system(67)),
        };
        let content = self.shares.get(&share).cloned().ok_or(Error::system(67))?;
        let Some(letter) = local.map(|l| l.to_ascii_uppercase()) else {
            self.deviceless.push(remote);
            return Ok(());
        };
        if self.nodes.contains_key(&key(&format!("{letter}:\\"))) || self.mapped.contains_key(&letter) {
            return Err(Error::system(85));
        }
        let root = format!("{letter}:\\");
        self.mkdir(&root);
        for (relative, data) in content {
            let Some(relative) = (if below.is_empty() { Some(relative.as_str()) } else { relative.strip_prefix(&below).and_then(|r| r.strip_prefix('\\')) }) else { continue };
            let full = path::join(&root, relative);
            match data {
                Some(data) => self.file_bytes(&full, &data),
                None => self.mkdir(&full),
            }
        }
        self.mapped.insert(letter, remote);
        Ok(())
    }

    fn cancel_connection(&mut self, name: &str) -> Result<(), Error> {
        let name = name.trim_end_matches('\\');
        let bytes = name.as_bytes();
        if bytes.len() == 2 && bytes[1] == b':' {
            let drive = (bytes[0] as char).to_ascii_uppercase();
            if self.mapped.remove(&drive).is_some() {
                let prefix = key(&format!("{drive}:\\"));
                self.nodes.retain(|k, _| !k.starts_with(&prefix));
                return Ok(());
            }
        } else if let Some(at) = self.deviceless.iter().position(|r| r.eq_ignore_ascii_case(name)) {
            self.deviceless.remove(at);
            return Ok(());
        }
        Err(Error::system(2250))
    }

    fn connections(&mut self) -> Vec<(Option<char>, String)> {
        let mut all: Vec<(Option<char>, String)> = self.mapped.iter().map(|(l, r)| (Some(*l), r.clone())).collect();
        all.extend(self.deviceless.iter().map(|r| (None, r.clone())));
        all
    }

    fn volume(&mut self, _drive: char) -> Option<Volume> {
        self.volume.clone()
    }

    fn std_handles(&mut self) -> [Handle; 3] {
        match self.procs.last() {
            Some(proc) => proc.handles,
            None => [Handle(1), Handle(2), Handle(3)],
        }
    }

    fn open(&mut self, full: &str, mode: OpenMode) -> Result<Handle, Error> {
        let k = key(full);
        match (self.nodes.get_mut(&k), mode) {
            (Some(node), _) if node.dir => return Err(Error::AccessDenied),
            (Some(node), OpenMode::Write) => {
                if node.attributes & attr::READONLY != 0 {
                    return Err(Error::AccessDenied);
                }
                node.data.clear();
            }
            (Some(_), _) => {}
            (None, OpenMode::Read) => {
                return Err(if self.parent_is_dir(full) { Error::FileNotFound } else { Error::PathNotFound })
            }
            (None, _) => {
                if !self.parent_is_dir(full) {
                    return Err(Error::PathNotFound);
                }
                let now = self.now;
                self.nodes.insert(
                    k.clone(),
                    FsNode { name: full.to_string(), dir: false, data: Vec::new(), attributes: attr::ARCHIVE, modified: now },
                );
            }
        }
        Ok(self.add_stream(Stream::File { key: k, pos: 0 }))
    }

    fn open_null(&mut self) -> Handle {
        self.add_stream(Stream::Null)
    }

    fn pipe(&mut self) -> Result<(Handle, Handle), Error> {
        self.next += 1;
        let id = self.next;
        let owner = self.procs.len();
        self.pipes.insert(id, Pipe { data: VecDeque::new(), writers: 1, readers: 1, owner });
        let reader = self.add_stream(Stream::PipeRead(id));
        let writer = self.add_stream(Stream::PipeWrite(id));
        Ok((reader, writer))
    }

    fn read(&mut self, handle: Handle, buf: &mut [u8]) -> Result<usize, Error> {
        match self.streams.get_mut(&handle.0) {
            Some(Stream::ConsoleIn) => {
                let mut n = 0;
                while n < buf.len() {
                    let Some(byte) = self.input.pop_front() else { break };
                    buf[n] = byte;
                    n += 1;
                    if byte == b'\n' {
                        break;
                    }
                }
                Ok(n)
            }
            Some(Stream::File { key, pos }) => {
                let data = self.nodes.get(key.as_str()).map(|n| n.data.as_slice()).unwrap_or(&[]);
                let n = buf.len().min(data.len().saturating_sub(*pos));
                buf[..n].copy_from_slice(&data[*pos..*pos + n]);
                *pos += n;
                Ok(n)
            }
            Some(Stream::PipeRead(id)) => {
                let pipe = self.pipes.get_mut(id).ok_or(Error::AccessDenied)?;
                if pipe.data.is_empty() && pipe.writers > 0 {
                    panic!("reading an empty pipe whose writing end is open would block forever");
                }
                let n = buf.len().min(pipe.data.len());
                for slot in buf.iter_mut().take(n) {
                    *slot = pipe.data.pop_front().unwrap_or(0);
                }
                Ok(n)
            }
            Some(Stream::Null) => Ok(0),
            _ => Err(Error::AccessDenied),
        }
    }

    fn write(&mut self, handle: Handle, bytes: &[u8]) -> Result<(), Error> {
        match self.streams.get(&handle.0).cloned() {
            Some(Stream::ConsoleOut) => {
                self.stdout.extend_from_slice(bytes);
                self.console.extend_from_slice(bytes);
                Ok(())
            }
            Some(Stream::ConsoleErr) => {
                self.stderr.extend_from_slice(bytes);
                self.console.extend_from_slice(bytes);
                Ok(())
            }
            Some(Stream::Null) => Ok(()),
            Some(Stream::File { key, .. }) => {
                let node = self.nodes.get_mut(&key).ok_or(Error::FileNotFound)?;
                node.data.extend_from_slice(bytes);
                Ok(())
            }
            Some(Stream::PipeWrite(id)) => self.pipe_write(id, bytes),
            _ => Err(Error::AccessDenied),
        }
    }

    fn close(&mut self, handle: Handle) {
        if handle.0 <= 3 {
            return;
        }
        match self.streams.remove(&handle.0) {
            Some(Stream::PipeWrite(id)) => {
                if let Some(pipe) = self.pipes.get_mut(&id) {
                    pipe.writers = pipe.writers.saturating_sub(1);
                }
            }
            Some(Stream::PipeRead(id)) => {
                if let Some(pipe) = self.pipes.get_mut(&id) {
                    pipe.readers = pipe.readers.saturating_sub(1);
                }
            }
            _ => {}
        }
    }

    fn is_console(&mut self, handle: Handle) -> bool {
        handle.0 <= 3
    }

    fn start(&mut self, info: &StartInfo) -> Result<Process, Error> {
        self.started.push(Started {
            program: info.program.to_string(),
            command_line: info.command_line.to_string(),
            directory: info.directory.to_string(),
            new_console: info.new_console,
            title: info.title.map(str::to_string),
        });
        if let Some(error) = self.refused.get(&key(info.program)) {
            return Err(error.clone());
        }
        let program = match self.programs.get(&key(info.program)) {
            Some(program) => program.clone(),
            None if self.exists(info.program) => return Err(Error::NotExecutable),
            None => return Err(Error::FileNotFound),
        };
        let (stdin, stdout, stderr) = if info.new_console {
            (Handle(1), Handle(2), Handle(3))
        } else {
            (info.stdin, info.stdout, info.stderr)
        };
        // The program holds its own copies of pipe writing ends while it
        // runs, and of a pipe's reading end it reads.
        let held = self.pipe_writers(&[stdout, stderr]);
        let reading = self.pipe_reader(stdin);
        self.hold(&held, reading, 1);
        self.next += 1;
        let id = self.next;
        self.procs.push(procs::ProcView::new([stdin, stdout, stderr], info));
        let code = {
            let mut run = ProgramRun {
                host: self,
                command_line: info.command_line.to_string(),
                directory: info.directory.to_string(),
                environment: info.environment.to_vec(),
                stdin,
                stdout,
                stderr,
            };
            program(&mut run)
        };
        self.hold(&held, reading, -1);
        if let Some(proc) = self.procs.pop() {
            self.overfilled.insert(id, proc.overfilled);
        }
        self.exits.insert(id, code);
        Ok(Process(id))
    }

    fn shell_open(&mut self, info: &OpenInfo) -> Result<Option<Process>, Error> {
        self.opened.push(Opened {
            file: info.file.to_string(),
            parameters: info.parameters.to_string(),
            directory: info.directory.to_string(),
        });
        let kind = match info.file.split_once("://") {
            Some((scheme, _)) => scheme.to_ascii_lowercase(),
            None => {
                let full = if path::drive_of(info.file).is_some() { info.file.to_string() } else { path::join(info.directory, info.file) };
                match self.metadata(&full) {
                    // A folder opens in a folder window: no process.
                    Ok(meta) if meta.is_dir() => return Ok(None),
                    Ok(_) => path::split_ext(path::file_name(&full)).1.to_ascii_lowercase(),
                    Err(error) => return Err(error),
                }
            }
        };
        let code = *self.associations.get(&kind).ok_or(Error::NoAssociation)?;
        self.next += 1;
        self.exits.insert(self.next, code);
        Ok(Some(Process(self.next)))
    }

    fn wait(&mut self, process: Process) -> u32 {
        self.check_not_blocked(process.0);
        self.exits.remove(&process.0).unwrap_or(0)
    }

    fn release(&mut self, process: Process) {
        self.overfilled.remove(&process.0);
    }

    fn clear_screen(&mut self, _handle: Handle) {
        self.cleared += 1;
    }

    fn set_title(&mut self, title: &str) {
        self.title = title.to_string();
    }
}
