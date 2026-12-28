//! "Compress to ZIP file" and "Extract": the shell's archive jobs.
//!
//! A job does its work a slice at a time ([`Job::step`]), so the desktop
//! goes on meanwhile and shows a progress window with Cancel. Compressing
//! writes the ZIP file under its final name and removes it if the job is
//! cancelled or fails; extracting writes each file under a temporary name
//! beside its destination and renames it when complete, so a cancelled or
//! failed file leaves nothing half-written (and a file it was to replace
//! is still there). Each file is checked against the user's rights as
//! Explorer's copying is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    time::Duration,
};

use super::volume::{join, VolPath, Volume};
use crate::archive::deflate::DEFAULT_LEVEL;
use crate::archive::zip::{Archive, EntryReader, Listing, ZipWriter};
use crate::win32::security::{access, Decision, FileOp, Token};

/// How much is read or written at a time.
const CHUNK: usize = 256 * 1024;

pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// A file on the volume, to read from.
fn open_reader(volume: &Volume, path: &[String], host: Option<&PathBuf>) -> Result<Box<dyn ReadSeek>, String> {
    match (volume, host) {
        (Volume::Host(_), Some(host)) => Ok(Box::new(fs::File::open(host).map_err(|e| e.to_string())?)),
        (Volume::Host(_), None) => {
            let host = volume.host_path(path).ok_or("not on a disk")?;
            Ok(Box::new(fs::File::open(host).map_err(|e| e.to_string())?))
        }
        (Volume::Image(_), _) => Ok(Box::new(std::io::Cursor::new(volume.read(path)?))),
    }
}

/// A ZIP file's directory and its entries as folders.
pub struct Opened {
    pub archive: Archive,
    pub listing: Listing,
}

/// Read a ZIP file's directory.
pub fn open(volume: &Volume, path: &[String]) -> Result<Opened, String> {
    let mut reader = open_reader(volume, path, None)?;
    let archive = Archive::read(&mut *reader).map_err(|e| e.0)?;
    let listing = Listing::new(&archive.entries);
    Ok(Opened { archive, listing })
}

/// Whether `token` may not do `op` to `path` (a guest path's check).
fn denied(volume: &Volume, token: &Token, op: FileOp, path: &[String]) -> bool {
    volume.writable() && access::file(token, op, &volume.guest_path(path), &|_| false) == Decision::Deny
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Where a job is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Working,
    /// A file is there already (its name): replace it?
    Ask(String),
    /// Finished; something to tell the user, if anything.
    Done(Option<String>),
    Failed(String),
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Replace,
    ReplaceAll,
    Skip,
    Cancel,
}

/// A file or folder to compress.
struct Source {
    path: VolPath,
    host: Option<PathBuf>,
    /// Its name in the archive (`/` between folders).
    name: String,
    is_dir: bool,
    size: u64,
    modified: u64,
}

/// Find everything under the items to compress, folders before what they
/// hold.
fn gather(volume: &Volume, token: &Token, path: &[String], host: Option<PathBuf>, name: String, out: &mut Vec<Source>) -> Result<(), String> {
    if denied(volume, token, FileOp::Read, path) {
        return Err(format!("Access is denied.\n\nYou do not have permission to open {}.", volume.guest_path(path)));
    }
    let metadata = host.as_ref().and_then(|h| fs::metadata(h).ok());
    let is_dir = metadata.as_ref().map(|m| m.is_dir()).unwrap_or_else(|| volume.is_dir(path));
    let modified = metadata
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or_else(unix_now);
    let size = metadata.as_ref().map(|m| m.len()).unwrap_or_else(|| volume.entry(path).map(|e| e.size).unwrap_or(0));
    out.push(Source { path: path.to_vec(), host: host.clone(), name: name.clone(), is_dir, size: if is_dir { 0 } else { size }, modified });
    if is_dir {
        for entry in volume.list(path)? {
            let child_host = host.as_ref().map(|h| h.join(&entry.name));
            gather(volume, token, &join(path, &entry.name), child_host, format!("{name}/{}", entry.name), out)?;
        }
    }
    Ok(())
}

struct Compress {
    sources: Vec<Source>,
    next: usize,
    writer: Option<ZipWriter<fs::File>>,
    output: PathBuf,
    reading: Option<Box<dyn ReadSeek>>,
}

/// A file being extracted.
struct Writing {
    reader: EntryReader,
    file: fs::File,
    temporary: PathBuf,
    target: PathBuf,
    /// The entry's last change (a Unix time): the file's, once written.
    modified: u64,
}

/// Something to extract: an entry (or a folder implied by entries' paths)
/// and where it goes, below the destination.
struct Plan {
    entry: Option<usize>,
    target: Vec<String>,
    is_dir: bool,
    size: u64,
}

struct Extract {
    reader: Box<dyn ReadSeek>,
    archive: Archive,
    plan: Vec<Plan>,
    next: usize,
    dest: VolPath,
    dest_host: PathBuf,
    replace_all: bool,
    /// The plan's item the question is about.
    asking: Option<usize>,
    /// Agreed to replace this one.
    replace: Option<usize>,
    writing: Option<Writing>,
    skipped: Vec<String>,
    buffer: Vec<u8>,
}

enum Kind {
    Compress(Compress),
    Extract(Extract),
}

pub struct Job {
    kind: Kind,
    volume: Volume,
    token: Token,
    /// The window's title ("Compressing..." or "Extracting...").
    pub title: String,
    /// The file being worked on.
    pub current: String,
    pub total: u64,
    pub done: u64,
    /// What to select when finished (the ZIP file, or the folder made).
    pub result: Option<VolPath>,
    finished: bool,
}

impl Job {
    /// Compress `items` (files and folders) into the ZIP file `output`.
    pub fn compress(volume: &Volume, token: &Token, items: &[VolPath], output: VolPath) -> Result<Self, String> {
        let mut sources = Vec::new();
        for item in items {
            let name = item.last().cloned().unwrap_or_default();
            gather(volume, token, item, volume.host_path(item), name, &mut sources)?;
        }
        // (On a drive that shows a host folder: the drive's own file, not
        // the host's through a link, #952.)
        let output_host = volume.host_path_to_change(&output).filter(|host| crate::win32::crt::own_to_replace(host)).ok_or("The disk is write-protected.")?;
        let file = fs::File::create(&output_host).map_err(|e| format!("Cannot create {}: {e}", volume.guest_path(&output)))?;
        let total = sources.iter().map(|s| s.size).sum();
        Ok(Self {
            kind: Kind::Compress(Compress { sources, next: 0, writer: Some(ZipWriter::new(file, DEFAULT_LEVEL)), output: output_host, reading: None }),
            volume: volume.clone(),
            token: token.clone(),
            title: "Compressing...".into(),
            current: String::new(),
            total,
            done: 0,
            result: Some(output),
            finished: false,
        })
    }

    /// Extract the ZIP file `zip` into the folder `dest` (made if missing):
    /// everything, or what `select` names — paths inside the archive, each
    /// put in `dest` by its name (what is below `base`, the folder of the
    /// archive they were picked in).
    pub fn extract(volume: &Volume, token: &Token, zip: &[String], select: Option<(&[String], &[Vec<String>])>, dest: VolPath) -> Result<Self, String> {
        let mut reader = open_reader(volume, zip, None)?;
        let archive = Archive::read(&mut *reader).map_err(|e| e.0)?;
        let listing = Listing::new(&archive.entries);
        let picked: Vec<(Vec<String>, bool, Option<usize>)> = match select {
            None => listing.all(),
            Some((_, items)) => items.iter().flat_map(|item| listing.under(item)).collect(),
        };
        let base = select.map(|(base, _)| base.len()).unwrap_or(0);
        let plan: Vec<Plan> = picked
            .into_iter()
            .filter(|(path, _, _)| path.len() > base)
            .map(|(path, is_dir, entry)| Plan {
                size: entry.map(|i| archive.entries[i].size).filter(|_| !is_dir).unwrap_or(0),
                entry,
                target: path[base..].to_vec(),
                is_dir,
            })
            .collect();
        // An entry that cannot be extracted (encrypted, an unknown method)
        // stops the job before anything is made.
        if let Some(why) = plan.iter().filter_map(|p| p.entry.filter(|_| !p.is_dir)).find_map(|i| archive.entries[i].unsupported()) {
            return Err(why);
        }
        let dest_host = volume.host_path_to_change(&dest).ok_or("The disk is write-protected.")?;
        let total = plan.iter().map(|p| p.size).sum();
        let skipped = if select.is_none() { listing.skipped.clone() } else { Vec::new() };
        Ok(Self {
            kind: Kind::Extract(Extract {
                reader,
                archive,
                plan,
                next: 0,
                dest: dest.clone(),
                dest_host,
                replace_all: false,
                asking: None,
                replace: None,
                writing: None,
                skipped,
                buffer: Vec::new(),
            }),
            volume: volume.clone(),
            token: token.clone(),
            title: "Extracting...".into(),
            current: String::new(),
            total,
            done: 0,
            result: Some(dest),
            finished: false,
        })
    }

    /// Work for about `budget` (at least one piece). An error, Cancel or
    /// the end leave the job finished.
    pub fn step(&mut self, budget: Duration) -> Status {
        if self.finished {
            return Status::Done(None);
        }
        // (The shell's time: a unit test's stands still, so its job does
        // all of a slice's work whatever the host's load, and a slice of
        // no time is one piece. By the machine's clock, a loaded host ended
        // the slice a test took for the whole job, #932.)
        let started = crate::shell::now();
        loop {
            let status = if matches!(self.kind, Kind::Compress(_)) { self.compress_piece() } else { self.extract_piece() };
            match status {
                Ok(Status::Working) => {}
                Ok(Status::Ask(name)) => return Status::Ask(name),
                Ok(done) => {
                    self.finished = true;
                    return done;
                }
                Err(why) => {
                    self.abandon();
                    return Status::Failed(why);
                }
            }
            if crate::shell::now().saturating_duration_since(started) >= budget {
                return Status::Working;
            }
        }
    }

    fn compress_piece(&mut self) -> Result<Status, String> {
        let Kind::Compress(job) = &mut self.kind else { unreachable!() };
        let writer = job.writer.as_mut().expect("writing");
        let fail = |e: crate::archive::zip::ZipError| format!("Cannot write the ZIP file: {e}");
        if let Some(reader) = &mut job.reading {
            let mut chunk = vec![0u8; CHUNK];
            let n = reader.read(&mut chunk).map_err(|e| format!("Cannot read {}: {e}", job.sources[job.next].name))?;
            if n > 0 {
                writer.write_data(&chunk[..n]).map_err(fail)?;
                self.done += n as u64;
                return Ok(Status::Working);
            }
            if writer.finish_file().map_err(fail)? {
                job.reading = None;
                job.next += 1;
            } else {
                // It did not get smaller: again, stored (counted once).
                reader.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
                self.done -= job.sources[job.next].size.min(self.done);
            }
            return Ok(Status::Working);
        }
        let Some(source) = job.sources.get(job.next) else {
            let writer = job.writer.take().expect("writing");
            writer.finish().map_err(fail)?;
            return Ok(Status::Done(None));
        };
        self.current = source.name.rsplit('/').next().unwrap_or("").to_string();
        if source.is_dir {
            writer.add_directory(&source.name, source.modified).map_err(fail)?;
            job.next += 1;
        } else {
            let reader = open_reader(&self.volume, &source.path, source.host.as_ref()).map_err(|e| format!("Cannot read {}: {e}", source.name))?;
            writer.start_file(&source.name, source.modified, source.size).map_err(fail)?;
            job.reading = Some(reader);
        }
        Ok(Status::Working)
    }

    fn extract_piece(&mut self) -> Result<Status, String> {
        let Kind::Extract(job) = &mut self.kind else { unreachable!() };
        if let Some(writing) = &mut job.writing {
            job.buffer.clear();
            let ended = writing.reader.read(&mut *job.reader, &mut job.buffer, CHUNK).map_err(|e| e.0)?;
            writing.file.write_all(&job.buffer).map_err(|e| format!("Cannot write {}: {e}", self.current))?;
            self.done += job.buffer.len() as u64;
            if ended {
                let writing = job.writing.take().expect("writing");
                let (temporary, target) = (writing.temporary, writing.target);
                // The file is as old as its entry says (#2442), as
                // Explorer's and every unzip tool's is; where the disk
                // cannot say so, it is new.
                let _ = writing.file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(writing.modified));
                drop(writing.file);
                if target.exists() {
                    let _ = fs::remove_file(&target);
                }
                fs::rename(&temporary, &target).map_err(|e| format!("Cannot write {}: {e}", self.current))?;
                job.next += 1;
            }
            return Ok(Status::Working);
        }
        if job.next == 0 && !job.dest_host.is_dir() {
            if denied(&self.volume, &self.token, FileOp::CreateFolder, &job.dest) {
                return Err(format!("Access is denied.\n\nYou need an administrator's permission to change {}.", self.volume.guest_path(&job.dest)));
            }
            fs::create_dir_all(&job.dest_host).map_err(|e| format!("Cannot create the folder {}: {e}", self.volume.guest_path(&job.dest)))?;
        }
        let Some(item) = job.plan.get(job.next) else {
            let message = (!job.skipped.is_empty()).then(|| {
                let shown: Vec<&str> = job.skipped.iter().take(5).map(String::as_str).collect();
                let more = if job.skipped.len() > 5 { format!("\n...and {} more.", job.skipped.len() - 5) } else { String::new() };
                format!("{} item(s) were not extracted, because they are not safe to extract on Windows (a name it cannot have, a path out of the folder, or a link):\n{}{more}", job.skipped.len(), shown.join("\n"))
            });
            return Ok(Status::Done(message));
        };
        let mut path = job.dest.clone();
        path.extend(item.target.iter().cloned());
        let mut target = job.dest_host.clone();
        for part in &item.target {
            target.push(part);
        }
        let name = item.target.last().cloned().unwrap_or_default();
        self.current = name.clone();
        let op = if item.is_dir { FileOp::CreateFolder } else { FileOp::Write };
        if denied(&self.volume, &self.token, op, &path) {
            return Err(format!("Access is denied.\n\nYou need an administrator's permission to change {}.", self.volume.guest_path(&path)));
        }
        // (The folders on the way the drive's own, #952: what is made in
        // them is not made in the host folder a drive shows.)
        crate::win32::crt::own_before_change(&target, false);
        if item.is_dir {
            if target.exists() && !target.is_dir() {
                return Err(format!("Cannot make the folder {}: a file with that name is there.", self.volume.guest_path(&path)));
            }
            fs::create_dir_all(&target).map_err(|e| format!("Cannot create the folder {}: {e}", self.volume.guest_path(&path)))?;
            job.next += 1;
            return Ok(Status::Working);
        }
        if target.is_dir() {
            return Err(format!("Cannot extract {}: a folder with that name is there.", self.volume.guest_path(&path)));
        }
        if target.exists() && !job.replace_all && job.replace != Some(job.next) {
            job.asking = Some(job.next);
            return Ok(Status::Ask(name));
        }
        let entry = &job.archive.entries[item.entry.expect("a file has an entry")];
        let reader = EntryReader::open(&mut *job.reader, entry).map_err(|e| e.0)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create the folder for {name}: {e}"))?;
        }
        let temporary = target.with_file_name(format!("{name}.otw-partial"));
        let file = fs::File::create(&temporary).map_err(|e| format!("Cannot write {}: {e}", self.volume.guest_path(&path)))?;
        job.writing = Some(Writing { reader, file, temporary, target, modified: entry.modified() });
        Ok(Status::Working)
    }

    /// Replace files that are there without asking.
    pub fn replace_all(&mut self) {
        if let Kind::Extract(job) = &mut self.kind {
            job.replace_all = true;
        }
    }

    /// The user's answer to [`Status::Ask`].
    pub fn answer(&mut self, answer: Answer) {
        let Kind::Extract(job) = &mut self.kind else {
            return;
        };
        let Some(index) = job.asking.take() else {
            return;
        };
        match answer {
            Answer::Replace => job.replace = Some(index),
            Answer::ReplaceAll => job.replace_all = true,
            Answer::Skip => {
                self.done += job.plan[index].size;
                job.next += 1;
            }
            Answer::Cancel => self.cancel(),
        }
    }

    /// Stop: remove the unfinished ZIP file, or the file being extracted.
    pub fn cancel(&mut self) {
        if !self.finished {
            self.abandon();
        }
    }

    fn abandon(&mut self) {
        self.finished = true;
        match &mut self.kind {
            Kind::Compress(job) => {
                job.reading = None;
                if let Some(writer) = job.writer.take() {
                    drop(writer.into_inner());
                }
                let _ = fs::remove_file(&job.output);
            }
            Kind::Extract(job) => {
                if let Some(writing) = job.writing.take() {
                    drop(writing.file);
                    let _ = fs::remove_file(&writing.temporary);
                }
            }
        }
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    /// The share done, 0 to 1000.
    pub fn permille(&self) -> u32 {
        if self.total == 0 {
            return 0;
        }
        (self.done.min(self.total) as u128 * 1000 / self.total as u128) as u32
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn temp(tag: &str) -> (Volume, PathBuf) {
        let root = crate::win32::crt::TestDir::new(&format!("archive-{tag}")).kept();
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        (Volume::Host(root.clone()), root)
    }

    fn path(text: &str) -> VolPath {
        super::super::volume::parse_path(text)
    }

    fn run(job: &mut Job) -> Status {
        loop {
            match job.step(Duration::ZERO) {
                Status::Working => {}
                other => return other,
            }
        }
    }

    fn noise(n: usize) -> Vec<u8> {
        let mut x = 88172645463325252u64;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    #[test]
    fn a_folder_compresses_and_extracts_back() {
        let (volume, root) = temp("round");
        fs::create_dir_all(root.join("Tree/sub/empty")).unwrap();
        fs::write(root.join("Tree/a.txt"), b"alpha ".repeat(10_000)).unwrap();
        fs::write(root.join("Tree/sub/Zażółć.bin"), noise(600_000)).unwrap();
        let token = Token::legacy();
        let mut job = Job::compress(&volume, &token, &[path("Tree")], path("Tree.zip")).unwrap();
        assert_eq!(run(&mut job), Status::Done(None));
        assert_eq!(job.done, job.total);
        let opened = open(&volume, &path("Tree.zip")).unwrap();
        let names: Vec<&str> = opened.archive.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Tree/", "Tree/sub/", "Tree/sub/empty/", "Tree/sub/Zażółć.bin", "Tree/a.txt"]);
        let mut job = Job::extract(&volume, &token, &path("Tree.zip"), None, path("Out")).unwrap();
        assert_eq!(run(&mut job), Status::Done(None));
        assert_eq!(fs::read(root.join("Out/Tree/a.txt")).unwrap(), b"alpha ".repeat(10_000));
        assert_eq!(fs::read(root.join("Out/Tree/sub/Zażółć.bin")).unwrap(), noise(600_000));
        assert!(root.join("Out/Tree/sub/empty").is_dir());
        // No temporary files are left.
        assert!(fs::read_dir(root.join("Out/Tree/sub")).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".otw-partial")));
        let _ = fs::remove_dir_all(root);
    }

    /// #932: a slice ends by the shell's time, which stands still in a
    /// unit test: a slice of any length does the whole job however loaded
    /// the host is, and a slice of no time one piece.
    #[test]
    fn a_tests_slice_is_the_whole_job_and_one_of_no_time_a_piece() {
        let (volume, root) = temp("slices");
        fs::write(root.join("big.bin"), noise(3 * CHUNK)).unwrap();
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("big.bin")], path("one.zip")).unwrap();
        assert_eq!(job.step(Duration::from_millis(1)), Status::Done(None));
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("big.bin")], path("pieces.zip")).unwrap();
        assert_eq!(job.step(Duration::ZERO), Status::Working);
        assert_eq!(run(&mut job), Status::Done(None));
        assert_eq!(fs::read(root.join("one.zip")).unwrap(), fs::read(root.join("pieces.zip")).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_cancelled_compression_leaves_no_archive() {
        let (volume, root) = temp("cancel-zip");
        fs::write(root.join("big.bin"), noise(3 * CHUNK)).unwrap();
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("big.bin")], path("big.zip")).unwrap();
        assert_eq!(job.step(Duration::ZERO), Status::Working);
        assert_eq!(job.step(Duration::ZERO), Status::Working);
        assert!(job.done > 0 && job.done < job.total);
        job.cancel();
        assert!(!root.join("big.zip").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_cancelled_extraction_removes_the_partial_file_and_keeps_the_old_one() {
        let (volume, root) = temp("cancel-unzip");
        fs::write(root.join("big.bin"), noise(4 * CHUNK)).unwrap();
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("big.bin")], path("big.zip")).unwrap();
        run(&mut job);
        fs::create_dir_all(root.join("Out")).unwrap();
        fs::write(root.join("Out/big.bin"), b"old").unwrap();
        let mut job = Job::extract(&volume, &Token::legacy(), &path("big.zip"), None, path("Out")).unwrap();
        assert_eq!(run(&mut job), Status::Ask("big.bin".into()));
        job.answer(Answer::Replace);
        assert_eq!(job.step(Duration::ZERO), Status::Working);
        assert_eq!(job.step(Duration::ZERO), Status::Working);
        assert!(root.join("Out/big.bin.otw-partial").exists());
        job.cancel();
        assert!(!root.join("Out/big.bin.otw-partial").exists());
        assert_eq!(fs::read(root.join("Out/big.bin")).unwrap(), b"old");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn existing_files_are_asked_about() {
        let (volume, root) = temp("ask");
        fs::create_dir_all(root.join("D")).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(root.join("D").join(name), name.repeat(10)).unwrap();
        }
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("D")], path("D.zip")).unwrap();
        run(&mut job);
        for name in ["a", "b", "c"] {
            fs::write(root.join("D").join(name), b"changed").unwrap();
        }
        // Skip a, replace b; then Replace all takes c without asking.
        let mut job = Job::extract(&volume, &Token::legacy(), &path("D.zip"), None, Vec::new()).unwrap();
        assert_eq!(run(&mut job), Status::Ask("a".into()));
        job.answer(Answer::Skip);
        assert_eq!(run(&mut job), Status::Ask("b".into()));
        job.answer(Answer::ReplaceAll);
        assert_eq!(run(&mut job), Status::Done(None));
        assert_eq!(fs::read(root.join("D/a")).unwrap(), b"changed");
        assert_eq!(fs::read(root.join("D/b")).unwrap(), b"bbbbbbbbbb");
        assert_eq!(fs::read(root.join("D/c")).unwrap(), b"cccccccccc");
        // Cancel at the question stops there.
        let mut job = Job::extract(&volume, &Token::legacy(), &path("D.zip"), None, Vec::new()).unwrap();
        assert_eq!(run(&mut job), Status::Ask("a".into()));
        job.answer(Answer::Cancel);
        assert!(job.finished());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unsafe_names_are_skipped_and_reported() {
        let (volume, root) = temp("slip");
        let mut writer = ZipWriter::new(fs::File::create(root.join("evil.zip")).unwrap(), 6);
        for name in ["../escape.txt", "/abs.txt", "C:/drive.txt", "ok/fine.txt", "bad?.txt"] {
            writer.start_file(name, 0, 4).unwrap();
            writer.write_data(b"evil").unwrap();
            while !writer.finish_file().unwrap() {
                writer.write_data(b"evil").unwrap();
            }
        }
        writer.finish().unwrap();
        fs::create_dir_all(root.join("Out")).unwrap();
        let mut job = Job::extract(&volume, &Token::legacy(), &path("evil.zip"), None, path("Out")).unwrap();
        let Status::Done(Some(message)) = run(&mut job) else { panic!("a report") };
        assert!(message.starts_with("4 item(s) were not extracted"), "{message}");
        assert_eq!(fs::read(root.join("Out/ok/fine.txt")).unwrap(), b"evil");
        assert!(!root.join("escape.txt").exists());
        assert_eq!(fs::read_dir(root.join("Out")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(root);
    }

    /// #2442: a symbolic link in a ZIP file (a Unix tool's) is not
    /// extracted, as a file or as a link, and the user is told; the rest
    /// is.
    #[test]
    fn a_symbolic_link_is_not_extracted_and_is_reported() {
        let (volume, root) = temp("symlink");
        let mut writer = ZipWriter::new(fs::File::create(root.join("links.zip")).unwrap(), 6);
        for (name, data) in [("real.txt", &b"real"[..]), ("link", b"../../outside/secret.txt")] {
            writer.start_file(name, 0, data.len() as u64).unwrap();
            writer.write_data(data).unwrap();
            while !writer.finish_file().unwrap() {
                writer.write_data(data).unwrap();
            }
        }
        writer.finish().unwrap();
        // The second entry's mode in the central directory: a link's
        // (S_IFLNK | 0777), as Info-ZIP on Unix writes it.
        let mut zip = fs::read(root.join("links.zip")).unwrap();
        let second = zip.windows(4).enumerate().filter(|(_, w)| *w == [0x50, 0x4B, 0x01, 0x02]).nth(1).unwrap().0;
        zip[second + 38..second + 42].copy_from_slice(&(0o120777u32 << 16).to_le_bytes());
        fs::write(root.join("links.zip"), zip).unwrap();
        let opened = open(&volume, &path("links.zip")).unwrap();
        assert_eq!(opened.listing.list(&[]).iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["real.txt"], "not shown in the folder window either");
        let mut job = Job::extract(&volume, &Token::legacy(), &path("links.zip"), None, path("Out")).unwrap();
        let Status::Done(Some(message)) = run(&mut job) else { panic!("a report") };
        assert!(message.starts_with("1 item(s) were not extracted") && message.contains("link: it is a symbolic link"), "{message}");
        assert_eq!(fs::read(root.join("Out/real.txt")).unwrap(), b"real");
        assert_eq!(fs::read_dir(root.join("Out")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(root);
    }

    /// #2442: an extracted file is as old as its entry says, not as new
    /// as the extraction.
    #[test]
    fn an_extracted_file_has_its_entrys_time() {
        let (volume, root) = temp("times");
        fs::write(root.join("old.txt"), b"written long ago").unwrap();
        // 2001-02-03 04:05:06 UTC.
        let then = std::time::UNIX_EPOCH + Duration::from_secs(981_173_106);
        fs::OpenOptions::new().write(true).open(root.join("old.txt")).unwrap().set_modified(then).unwrap();
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("old.txt")], path("old.zip")).unwrap();
        assert_eq!(run(&mut job), Status::Done(None));
        assert_eq!(open(&volume, &path("old.zip")).unwrap().archive.entries[0].modified() / 2, 981_173_106 / 2, "kept in the ZIP file (to DOS time's two seconds)");
        let mut job = Job::extract(&volume, &Token::legacy(), &path("old.zip"), None, path("Out")).unwrap();
        assert_eq!(run(&mut job), Status::Done(None));
        let extracted = fs::metadata(root.join("Out/old.txt")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(extracted / 2, 981_173_106 / 2);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn picked_items_extract_by_their_own_names() {
        let (volume, root) = temp("pick");
        fs::create_dir_all(root.join("T/docs/img")).unwrap();
        fs::write(root.join("T/docs/readme.txt"), b"read me").unwrap();
        fs::write(root.join("T/docs/img/a.png"), b"png").unwrap();
        fs::write(root.join("T/top.txt"), b"top").unwrap();
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("T")], path("T.zip")).unwrap();
        run(&mut job);
        // Browsing T.zip\T\docs, copying img and readme.txt to Out.
        let base = vec!["T".to_string(), "docs".to_string()];
        let items = vec![join(&base, "img"), join(&base, "readme.txt")];
        let mut job = Job::extract(&volume, &Token::legacy(), &path("T.zip"), Some((&base, &items)), path("Out")).unwrap();
        assert_eq!(run(&mut job), Status::Done(None));
        assert_eq!(fs::read(root.join("Out/readme.txt")).unwrap(), b"read me");
        assert_eq!(fs::read(root.join("Out/img/a.png")).unwrap(), b"png");
        assert!(!root.join("Out/top.txt").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unsupported_entries_stop_the_job_before_anything_is_made() {
        let (volume, root) = temp("unsupported");
        fs::write(root.join("bz.zip"), include_bytes!("../../crates/otw-fs/src/archive/zip/testdata/fx-bz2.zip")).unwrap();
        fs::write(root.join("enc.zip"), include_bytes!("../../crates/otw-fs/src/archive/zip/testdata/fx-enc.zip")).unwrap();
        let Err(why) = Job::extract(&volume, &Token::legacy(), &path("bz.zip"), None, path("Out")) else { panic!("refused") };
        assert!(why.contains("BZip2"), "{why}");
        let Err(why) = Job::extract(&volume, &Token::legacy(), &path("enc.zip"), None, path("Out")) else { panic!("refused") };
        assert!(why.contains("encrypted"), "{why}");
        assert!(!root.join("Out").exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_damaged_entry_fails_and_leaves_nothing() {
        let (volume, root) = temp("crc");
        fs::write(root.join("f.txt"), b"some text some text some text").unwrap();
        let mut job = Job::compress(&volume, &Token::legacy(), &[path("f.txt")], path("f.zip")).unwrap();
        run(&mut job);
        let mut zip = fs::read(root.join("f.zip")).unwrap();
        let central = zip.windows(4).position(|w| w == [0x50, 0x4B, 0x01, 0x02]).unwrap();
        zip[central + 16] ^= 0xFF;
        fs::write(root.join("f.zip"), zip).unwrap();
        let mut job = Job::extract(&volume, &Token::legacy(), &path("f.zip"), None, path("Out")).unwrap();
        let Status::Failed(why) = run(&mut job) else { panic!("fails") };
        assert!(why.contains("CRC"), "{why}");
        assert_eq!(fs::read_dir(root.join("Out")).unwrap().count(), 0);
        let _ = fs::remove_dir_all(root);
    }
}
