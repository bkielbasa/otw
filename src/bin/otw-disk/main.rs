//! otw-disk: change the drive C: partition of an OTW disk image in place,
//! with OTW's own FAT32 writer (what the kernel uses at run time), so a
//! rebuilt image keeps what was saved, downloaded and installed on it.
//!
//!     otw-disk sync IMAGE LABEL [--replace] DIRECTORY[+DIRECTORY...]...
//!     otw-disk space IMAGE LABEL [--grow MIB] [--replace] DIRECTORY[+DIRECTORY...]...
//!     otw-disk grow IMAGE LABEL MIB
//!     otw-disk check IMAGE LABEL
//!     otw-disk link FILE TARGET [DESCRIPTION]
//!
//! `sync` copies each directory's tree into partition LABEL (by its GPT
//! name), the groups of directories in turn: folders and files that are
//! not there are added; with `--replace` (before a group), files that are
//! there with other contents are written again. Nothing on the partition
//! is removed. It works out first what it will take of the free space,
//! and stops before writing anything if that is not there.
//!
//! `space` says what such a sync would take and what is free, and fails
//! (saying what to do) if it does not fit; with `--grow`, what is free
//! once the partition is MIB MiB larger.
//!
//! `grow` makes partition LABEL, the disk's last, MIB MiB larger, and the
//! FAT32 volume in it: the image file grows and the partition table's
//! backup moves to its new end. The grown image is checked before it takes
//! the old one's place.
//!
//! `check` checks the volume as `fsck.fat -n` would.
//!
//! `link` writes a Windows shell link (.lnk) to TARGET (a path on the
//! guest, `C:\...`), with its ARGUMENTS if given, into the host file FILE:
//! a desktop, Start menu or Startup folder shortcut to put on drive C:.
//!
//! `pack-kernel` makes the kernel the ESP holds and releases offer: the
//! boot stub (`baremetal/boot`) with the kernel deflated in it (#1782);
//! `unpack-kernel` gives the kernel back. `kernel-room` fails when a
//! kernel's update does not fit the ESP of new images or of OTW 0.5.0's
//! (`otw_vm::update::room`).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use otw_vm::fat32::{Fat32Error, Fat32FileSystem, Volume};

mod gpt;
mod grow;
mod plan;

use gpt::{Gpt, SECTOR};

/// A partition of an image file, as a FAT32 volume.
struct PartitionFile {
    file: Mutex<File>,
    offset: u64,
    size: u64,
}

impl Volume for PartitionFile {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<(), Fat32Error> {
        if offset + buffer.len() as u64 > self.size {
            return Err(Fat32Error::OutOfBounds(offset, buffer.len()));
        }
        let mut file = self.file.lock().unwrap();
        file.seek(SeekFrom::Start(self.offset + offset)).map_err(|_| Fat32Error::Io("seek"))?;
        file.read_exact(buffer).map_err(|_| Fat32Error::Io("read"))
    }

    fn writable(&self) -> bool {
        true
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<(), Fat32Error> {
        if offset + data.len() as u64 > self.size {
            return Err(Fat32Error::OutOfBounds(offset, data.len()));
        }
        let mut file = self.file.lock().unwrap();
        file.seek(SeekFrom::Start(self.offset + offset)).map_err(|_| Fat32Error::Io("seek"))?;
        file.write_all(data).map_err(|_| Fat32Error::Io("write"))
    }

    fn flush(&self) -> Result<(), Fat32Error> {
        Ok(())
    }
}

#[derive(Default)]
struct Counts {
    added: usize,
    replaced: usize,
    kept: usize,
    folders: usize,
}

/// Copy `host`'s tree into `guest` (a path on the volume, "" for the root).
fn sync(fs: &Fat32FileSystem, host: &Path, guest: &str, replace: bool, counts: &mut Counts) -> Result<(), String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(host)
        .map_err(|e| format!("{}: {e}", host.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    names.sort();
    let existing = fs.list(if guest.is_empty() { "/" } else { guest }).map_err(|e| format!("{guest}: {e}"))?;
    for path in names {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        let target = format!("{guest}/{name}");
        let there = existing.iter().find(|e| e.name.eq_ignore_ascii_case(name));
        if meta.is_dir() {
            match there {
                Some(entry) if entry.is_directory() => {}
                Some(_) => return Err(format!("{target} is a file on the disk, a folder here")),
                None => {
                    fs.create_dir(&target).map_err(|e| format!("{target}: {e}"))?;
                    counts.folders += 1;
                }
            }
            sync(fs, &path, &target, replace, counts)?;
        } else if meta.is_file() {
            match there {
                Some(entry) if entry.is_directory() => return Err(format!("{target} is a folder on the disk, a file here")),
                Some(entry) => {
                    if !replace {
                        counts.kept += 1;
                        continue;
                    }
                    let data = std::fs::read(&path).map_err(|e| e.to_string())?;
                    if entry.size as u64 == data.len() as u64 && fs.read_file_entry(entry).ok().as_deref() == Some(&data[..]) {
                        counts.kept += 1;
                        continue;
                    }
                    fs.write_file(&target, &data).map_err(|e| format!("{target}: {e}"))?;
                    counts.replaced += 1;
                }
                None => {
                    let data = std::fs::read(&path).map_err(|e| e.to_string())?;
                    fs.write_file(&target, &data).map_err(|e| format!("{target}: {e}"))?;
                    counts.added += 1;
                }
            }
        }
    }
    Ok(())
}

/// The shell link to `target` (its folder is where it starts).
fn shortcut(target: &str, description: &str, arguments: &str) -> Vec<u8> {
    // (A program in a drive's root starts in `C:\\`, not `C:`, C:'s current
    // directory, #1586.)
    let working_dir = otw_vm::win32::crt::split_folder(target.as_bytes()).map(|(dir, _)| String::from_utf8_lossy(dir).into_owned()).unwrap_or_default();
    otw_vm::win32::lnk::write(&otw_vm::win32::lnk::ShellLink {
        target: target.to_string(),
        arguments: arguments.to_string(),
        working_dir,
        description: description.to_string(),
        ..Default::default()
    })
}

const USAGE: &str = "usage: otw-disk sync IMAGE LABEL [--replace] DIRECTORY[+DIRECTORY...]...
       otw-disk space IMAGE LABEL [--grow MIB] [--replace] DIRECTORY[+DIRECTORY...]...
       otw-disk grow IMAGE LABEL MIB
       otw-disk check IMAGE LABEL
       otw-disk link FILE TARGET [DESCRIPTION [ARGUMENTS]]
       otw-disk symbols MAP OUT
       otw-disk crash-stack MAP|SYMBOLS SHORT-REPORT
       otw-disk cat IMAGE LABEL PATH
       otw-disk pack-kernel STUB KERNEL OUT
       otw-disk unpack-kernel PACKED OUT
       otw-disk kernel-room [--esp-mib MIB] [--arch x86_64|aarch64] KERNEL [SYMBOLS]";

/// `kernel-room`: whether a kernel's update fits the ESP of the images
/// built now (`--esp-mib`, default 256) and the 40 MiB one of OTW 0.5.0's
/// installations (#1782), rehearsed with OTW's FAT32 and staging code.
fn kernel_room(args: &[String]) -> Result<String, String> {
    use otw_vm::update::room;
    let (mut mib, mut arch, mut files) = (256u32, String::from("x86_64"), Vec::new());
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--esp-mib" => mib = rest.next().and_then(|m| m.parse().ok()).ok_or("--esp-mib needs a number of MiB")?,
            "--arch" => arch = rest.next().cloned().ok_or("--arch needs x86_64 or aarch64")?,
            _ => files.push(arg),
        }
    }
    let size = |path: &String| std::fs::metadata(path).map(|m| m.len()).map_err(|e| format!("{path}: {e}"));
    let new = match files.as_slice() {
        [kernel] => room::Sizes { kernel: size(kernel)?, symbols: 0 },
        [kernel, symbols] => room::Sizes { kernel: size(kernel)?, symbols: size(symbols)? },
        _ => return Err(USAGE.into()),
    };
    let (lines, ok) = room::check(mib, &arch, new);
    let report = format!("kernel {} bytes, symbols {} bytes ({arch}):\n  {}", new.kernel, new.symbols, lines.join("\n  "));
    if ok {
        Ok(report)
    } else {
        Err(format!("the kernel's update does not fit the boot partition:\n{report}"))
    }
}

/// The volume in partition `label` of `image`.
fn open_volume(image: &str, label: &str) -> Result<Fat32FileSystem, String> {
    let mut file = OpenOptions::new().read(true).write(true).open(image).map_err(|e| format!("{image}: {e}"))?;
    let partition = Gpt::read(&mut file).map_err(|e| format!("{image}: {e}"))?.find(label)?;
    let volume = Arc::new(PartitionFile { file: Mutex::new(file), offset: partition.first * SECTOR, size: (partition.last + 1 - partition.first) * SECTOR });
    let mut fs = Fat32FileSystem::from_volume(volume).map_err(|e| format!("{label}: {e}"))?;
    fs.set_clock(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    Ok(fs)
}

/// Groups of directories, each `[--replace] DIRECTORY[+DIRECTORY...]`.
fn groups(args: &[String]) -> Result<Vec<(Vec<String>, bool)>, String> {
    let mut groups = Vec::new();
    let mut replace = false;
    for arg in args {
        if arg == "--replace" {
            replace = true;
            continue;
        }
        groups.push((arg.split('+').filter(|d| !d.is_empty()).map(str::to_string).collect(), replace));
        replace = false;
    }
    if groups.is_empty() || replace {
        return Err(USAGE.into());
    }
    Ok(groups)
}

fn mib(clusters: u64, cluster_size: u64) -> String {
    format!("{:.1} MiB", plan::Space::mib(clusters, cluster_size))
}

/// Whether what a sync takes (`space`) fits, once grown by `grown` (MiB,
/// clusters added); what to do if not (`smallest_growth`: the fewest MiB
/// that add that many clusters).
fn fits(label: &str, space: &plan::Space, grown: Option<(u64, u64)>, smallest_growth: impl Fn(u64) -> Option<u64>) -> Result<String, String> {
    let size = space.cluster_size;
    let free = space.free + grown.map_or(0, |(_, clusters)| clusters);
    let after = grown.map_or(String::new(), |(mib, _)| format!(" once grown by {mib} MiB"));
    if space.needed <= free {
        return Ok(format!("{label}: this takes {} of the {} free{after}", mib(space.needed, size), mib(free, size)));
    }
    let grow_hint = match smallest_growth(space.needed - space.free) {
        Some(at_least) => format!(
            "or grow drive C: by at least {at_least} MiB, more to leave room for programs \
             (e.g. OTW_DRIVE_C_GROW={} make image)",
            at_least.max(1024)
        ),
        None => String::from("or grow drive C: (OTW_DRIVE_C_GROW=<MiB> make image)"),
    };
    Err(format!(
        "{label}: not enough room: this needs {} and {} is free{after} ({} short).\n\
         Nothing was changed. Make room on C: (uninstall programs, delete downloads), \
         {grow_hint}, or start over with an empty drive C: (OTW_FRESH=1 make image).",
        mib(space.needed, size),
        mib(free, size),
        mib(space.needed - free, size),
    ))
}

/// An error if a program (QEMU) holds a lock on the image.
#[cfg(unix)]
fn in_use(image: &str) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let file = OpenOptions::new().read(true).write(true).open(image).map_err(|e| format!("{image}: {e}"))?;
    // SAFETY: lockf only tests for a lock on a descriptor owned here.
    if unsafe { libc::lockf(file.as_raw_fd(), libc::F_TEST, 0) } != 0 {
        return Err(format!("{image} is in use (a VM is running on it): stop it first"));
    }
    Ok(())
}

/// No lockf on a Windows host: only that the image can be opened for writing.
#[cfg(not(unix))]
fn in_use(image: &str) -> Result<(), String> {
    OpenOptions::new().read(true).write(true).open(image).map(|_| ()).map_err(|e| format!("{image}: {e}"))
}

fn megabytes(text: &str) -> Result<u64, String> {
    text.parse().ok().filter(|&m| m > 0).ok_or_else(|| format!("not a number of MiB: {text}"))
}

fn run(args: &[String]) -> Result<String, String> {
    let sectors = |mib: u64| mib * (1 << 20) / SECTOR;
    match args {
        [command, file, target, rest @ ..] if command == "link" => {
            let description = rest.first().map(String::as_str).unwrap_or("");
            let arguments = rest.get(1).map(String::as_str).unwrap_or("");
            std::fs::write(file, shortcut(target, description, arguments)).map_err(|e| format!("{file}: {e}"))?;
            Ok(format!("{file}: a shortcut to {target}"))
        }
        [command, image, label, path] if command == "cat" => {
            // A file of the image, e.g. the kernel's crash report (#28).
            let bytes = open_volume(image, label)?.read_file(path).map_err(|e| format!("{path}: {e}"))?;
            Ok(String::from_utf8_lossy(&bytes).trim_end().to_string())
        }
        [command, map, out] if command == "symbols" => {
            // The kernel's function names for its crash screen (#28), from
            // the linker's map.
            let text = std::fs::read_to_string(map).map_err(|e| format!("{map}: {e}"))?;
            let symbols = otw_vm::kernel::crash::Symbols::from_map(&text).ok_or_else(|| format!("{map}: not a linker map"))?;
            std::fs::write(out, symbols.text()).map_err(|e| format!("{out}: {e}"))?;
            Ok(format!("{out}: {} function names of build {:08x}", symbols.entries.len(), symbols.timestamp))
        }
        [command, stub, kernel, out] if command == "pack-kernel" => {
            // The kernel as the ESP keeps it (#1782): the boot stub with
            // the kernel deflated in it.
            let read = |path: &String| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
            let kernel_bytes = read(kernel)?;
            let packed = otw_vm::update::packed::pack(&read(stub)?, &kernel_bytes)?;
            // Checked before it is used: what the stub will inflate.
            if otw_vm::update::packed::unpack(&packed)? != kernel_bytes {
                return Err(format!("{out}: does not unpack to {kernel}"));
            }
            std::fs::write(out, &packed).map_err(|e| format!("{out}: {e}"))?;
            Ok(format!("{out}: {kernel} packed, {} bytes of {} ({}%)", packed.len(), kernel_bytes.len(), packed.len() * 100 / kernel_bytes.len().max(1)))
        }
        [command, packed, out] if command == "unpack-kernel" => {
            let bytes = std::fs::read(packed).map_err(|e| format!("{packed}: {e}"))?;
            let kernel = otw_vm::update::packed::unpack(&bytes).map_err(|e| format!("{packed}: {e}"))?;
            std::fs::write(out, &kernel).map_err(|e| format!("{out}: {e}"))?;
            Ok(format!("{out}: the kernel, {} bytes", kernel.len()))
        }
        [command, rest @ ..] if command == "kernel-room" => kernel_room(rest),
        [command, symbols, short] if command == "crash-stack" => {
            // The crash screen's short form (its QR code or the line under
            // it, #485) as the named stack, with the build's map or
            // symbol file.
            let text = std::fs::read_to_string(symbols).map_err(|e| format!("{symbols}: {e}"))?;
            let symbols = if text.starts_with("OTW-SYMBOLS ") {
                otw_vm::kernel::crash::Symbols::parse(&text)
            } else {
                otw_vm::kernel::crash::Symbols::from_map(&text)
            }
            .ok_or_else(|| format!("{symbols}: neither a linker map nor a symbol file"))?;
            let short = otw_vm::kernel::crash::short::Short::parse(short).ok_or("not a crash report's short form (or its checksum is wrong)")?;
            Ok(short.named(Some(&symbols)).trim_end().to_string())
        }
        [command, image, label, mib] if command == "grow" => {
            let mib = megabytes(mib)?;
            in_use(image)?;
            grow::grow(Path::new(image), label, sectors(mib))
        }
        [command, image, label] if command == "check" => {
            let report = open_volume(image, label)?.check().map_err(|e| e.to_string())?;
            let summary = format!(
                "{label}: {} files, {} folders; {} clusters used, {} free, {} lost",
                report.files, report.directories, report.used_clusters, report.free_clusters, report.lost_clusters
            );
            if report.problems.is_empty() {
                Ok(summary)
            } else {
                Err(format!("{summary}\n  {}", report.problems.join("\n  ")))
            }
        }
        [command, image, label, rest @ ..] if command == "space" => {
            let (grow_mib, rest) = match rest {
                [flag, mib, rest @ ..] if flag == "--grow" => (Some(megabytes(mib)?), rest),
                _ => (None, rest),
            };
            let groups = groups(rest)?;
            let space = plan::space(&open_volume(image, label)?, &groups)?;
            let added = |mib: u64| -> Result<u64, String> {
                let mut file = File::open(image).map_err(|e| format!("{image}: {e}"))?;
                Ok(grow::plan(&mut file, label, sectors(mib))?.added_clusters() as u64)
            };
            let grown = match grow_mib {
                Some(mib) => Some((mib, added(mib)?)),
                None => None,
            };
            // The fewest MiB that add `clusters`.
            let smallest = |clusters: u64| {
                let start = (clusters * space.cluster_size).div_ceil(1 << 20).max(1);
                (start..start + 64).find(|&mib| added(mib).is_ok_and(|added| added >= clusters))
            };
            fits(label, &space, grown, smallest)
        }
        [command, image, label, rest @ ..] if command == "sync" => {
            let groups = groups(rest)?;
            let fs = open_volume(image, label)?;
            fits(label, &plan::space(&fs, &groups)?, None, |_| None)?;
            let mut counts = Counts::default();
            for (directories, replace) in &groups {
                for directory in directories {
                    sync(&fs, Path::new(directory), "", *replace, &mut counts)?;
                }
            }
            Ok(format!(
                "{label}: {} files added, {} replaced, {} kept; {} folders made",
                counts.added, counts.replaced, counts.kept, counts.folders
            ))
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("otw-disk: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_start_in_their_target_folder() {
        let bytes = shortcut("C:\\Program Files\\App Center\\app-center-gui.exe", "App Center", "");
        let link = otw_vm::win32::lnk::read(&bytes).unwrap();
        assert_eq!(link.target, "C:\\Program Files\\App Center\\app-center-gui.exe");
        assert_eq!(link.working_dir, "C:\\Program Files\\App Center");
        assert_eq!(link.description, "App Center");
        // A program in a drive's root starts in the root (`C:\\`, not `C:`).
        assert_eq!(otw_vm::win32::lnk::read(&shortcut("C:\\SETUP.EXE", "", "")).unwrap().working_dir, "C:\\");
        assert_eq!(link.arguments, "");
        // A Startup folder's shortcut with the program's arguments.
        let link = otw_vm::win32::lnk::read(&shortcut("C:\\OTW\\NETSTAT.EXE", "", "260 flip")).unwrap();
        assert_eq!((link.target.as_str(), link.arguments.as_str()), ("C:\\OTW\\NETSTAT.EXE", "260 flip"));
    }

    #[test]
    fn groups_of_folders_each_with_or_without_replace() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            groups(&args(&["--replace", "extra", "c+d"])).unwrap(),
            vec![(vec!["extra".to_string()], true), (vec!["c".to_string(), "d".to_string()], false)]
        );
        assert!(groups(&args(&["--replace"])).is_err());
        assert!(groups(&[]).is_err());
    }

    #[test]
    fn an_update_that_does_not_fit_says_by_how_much_and_what_to_do() {
        let space = plan::Space { needed: 1000, free: 40, cluster_size: 8192 };
        let error = fits("OTW-C", &space, None, |clusters| Some(clusters * 8192 / (1 << 20) + 1)).unwrap_err();
        assert!(error.contains("needs 7.8 MiB and 0.3 MiB is free (7.5 MiB short)"), "{error}");
        assert!(error.contains("Nothing was changed"), "{error}");
        assert!(error.contains("by at least 8 MiB"), "{error}");
        assert!(error.contains("OTW_DRIVE_C_GROW=1024 make image"), "{error}");
        // Grown enough, it fits.
        let fine = fits("OTW-C", &space, Some((1024, 130_000)), |_| None).unwrap();
        assert!(fine.contains("once grown by 1024 MiB"), "{fine}");
        assert!(fits("OTW-C", &space, Some((1, 100)), |_| None).unwrap_err().contains("once grown by 1 MiB"));
    }

    #[test]
    fn a_sync_that_does_not_fit_writes_nothing() {
        let path = grow::tests::image("sync-full.img", 8192, 1);
        let image = path.to_string_lossy().into_owned();
        let fs = open_volume(&image, "OTW-C").unwrap();
        let free = fs.free_cluster_count().unwrap() as usize;
        fs.write_file("/big.bin", &vec![5u8; (free - 2) * 512]).unwrap();
        let host = gpt::tests::scratch("sync-full");
        std::fs::remove_dir_all(&host).ok();
        std::fs::create_dir_all(host.join("A")).unwrap();
        std::fs::write(host.join("A/one.bin"), [1u8; 100]).unwrap();
        std::fs::write(host.join("A/two.bin"), [2u8; 2000]).unwrap();
        let before = std::fs::read(&path).unwrap();
        let args: Vec<String> = ["sync", &image, "OTW-C", "--replace", &host.to_string_lossy()].iter().map(|s| s.to_string()).collect();
        let error = run(&args).unwrap_err();
        assert!(error.contains("not enough room"), "{error}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "the image was changed");
        // Grown, it fits and goes through.
        run(&["grow", &image, "OTW-C", "1"].map(String::from)).unwrap();
        let space = run(&["space".to_string(), image.clone(), "OTW-C".into(), "--replace".into(), host.to_string_lossy().into()]).unwrap();
        assert!(space.contains("this takes"), "{space}");
        run(&args).unwrap();
        let fs = open_volume(&image, "OTW-C").unwrap();
        assert_eq!(fs.read_file("/A/two.bin").unwrap(), [2u8; 2000]);
        assert!(run(&["check", &image, "OTW-C"].map(String::from)).unwrap().contains("0 lost"));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn a_file_of_the_image_is_printed_and_a_linker_map_becomes_symbols() {
        let path = grow::tests::image("cat.img", 8192, 1);
        let image = path.to_string_lossy().into_owned();
        open_volume(&image, "OTW-C").unwrap().write_file("/CRASH.TXT", b"OTW has stopped.\nReason: forced\n").unwrap();
        assert_eq!(run(&["cat", &image, "OTW-C", "CRASH.TXT"].map(String::from)).unwrap(), "OTW has stopped.\nReason: forced");
        assert!(run(&["cat", &image, "OTW-C", "MISSING.TXT"].map(String::from)).is_err());
        std::fs::remove_file(path).ok();
        let dir = gpt::tests::scratch("symbols");
        std::fs::create_dir_all(&dir).unwrap();
        let (map, out) = (dir.join("kernel.map"), dir.join("KERNEL.SYM"));
        std::fs::write(&map, " Timestamp is 12cea600 (x)\n Preferred load address is 0000000140000000\n 0001:00001000       _RNvCs1_10otw_kernel5fatal 0000000140002000     a.o\n").unwrap();
        let said = run(&["symbols".to_string(), map.to_string_lossy().into(), out.to_string_lossy().into()]).unwrap();
        assert!(said.ends_with("1 function names of build 12cea600"), "{said}");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "OTW-SYMBOLS 12cea600\n2000 otw_kernel::fatal\n");
        // The crash screen's short form, named with the map or the
        // symbol file (#485).
        let report = otw_vm::kernel::crash::Report {
            reason: "forced".into(),
            version: "0.4.0".into(),
            frames: otw_vm::kernel::crash::Report::name_frames(&[0x1_4000_2010], 0x1_4000_0000, None),
            image_base: 0x1_4000_0000,
            ..Default::default()
        };
        let short = otw_vm::kernel::crash::short::Short::of(&report, 0x12CE_A600, "x64").text();
        for file in [&map, &out] {
            let said = run(&["crash-stack".to_string(), file.to_string_lossy().into(), short.clone()]).unwrap();
            assert!(said.ends_with("Stack:\n  #0  otw-kernel.efi+0x2010 otw_kernel::fatal+0x10"), "{said}");
        }
        assert!(run(&["crash-stack".to_string(), out.to_string_lossy().into(), "OTW1|garbage".into()]).is_err());
    }
}
