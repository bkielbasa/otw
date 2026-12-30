//! A program that cannot start because the Visual C++ runtime is missing
//! (#2969): when the setup of the runtime came with the program, OTW offers
//! to run it, then starts the program again. OTW ships and downloads no
//! Microsoft file.
//!
//! What is here decides and says; the kernel's side (`Host`) asks the
//! user, elevates and runs. A file is run only when its Authenticode
//! signature checks out as Microsoft's, against OTW's own roots, and its
//! version resource says which runtime it sets up: its name proves
//! nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::RefCell;

use crate::win32::SharedState;
use crate::kernel::pe::{PeImage, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386};
use crate::win32::dlls::{builtin_dll, StartQuestions};
use crate::win32::security::{Sid, Token};
use crate::win32::trust::{self, authenticode, pkcs7};

/// SEM_FAILCRITICALERRORS: the program asked for no error boxes.
const SEM_FAILCRITICALERRORS: u32 = 1;
/// A setup is not read when it is larger (vc_redist is some 25 MB).
const LARGEST_SETUP: u64 = 100 << 20;
/// The files of a folder, or folders of `_CommonRedist\vcredist`, looked
/// at, and the candidates kept: the search is bounded.
const MOST_ENTRIES: usize = 4096;
const MOST_FOLDERS: usize = 32;
const MOST_CANDIDATES: usize = 8;

/// The runtime's architecture, by the program's machine type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X86,
    X64,
    Arm64,
}

impl Arch {
    pub fn of(machine: u16) -> Option<Self> {
        match machine {
            IMAGE_FILE_MACHINE_I386 => Some(Self::X86),
            IMAGE_FILE_MACHINE_AMD64 => Some(Self::X64),
            IMAGE_FILE_MACHINE_ARM64 => Some(Self::Arm64),
            _ => None,
        }
    }

    /// As Microsoft's names write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X64 => "x64",
            Self::Arm64 => "Arm64",
        }
    }
}

/// Whether `dll` is one the Visual C++ 14 redistributable installs (not a
/// debug build of one, which it does not).
pub fn is_runtime_dll(dll: &str) -> bool {
    let name = dll.rsplit(['\\', '/']).next().unwrap_or(dll).to_ascii_lowercase();
    let stem = name.strip_suffix(".dll").unwrap_or(&name);
    if ["concrt140", "vccorlib140", "vcomp140"].contains(&stem) {
        return true;
    }
    ["msvcp140", "vcruntime140", "mfc140", "mfcm140"].iter().any(|family| {
        stem.strip_prefix(family)
            .is_some_and(|rest| !(rest.ends_with('d') || rest.starts_with('d') || rest.starts_with("ud")))
    })
}

/// Whether every DLL the modules of a process import that is neither among
/// them nor the system's is the runtime's (and there is one).
pub fn only_runtime_missing(modules: &[(&str, &PeImage)]) -> bool {
    let stem = |name: &str| {
        let name = name.to_ascii_lowercase();
        name.strip_suffix(".dll").map(String::from).unwrap_or(name)
    };
    let mut any = false;
    for (_, image) in modules {
        for import in &image.imports {
            if builtin_dll(&import.dll) || modules.iter().any(|(name, _)| stem(name) == stem(&import.dll)) {
                continue;
            }
            if !is_runtime_dll(&import.dll) {
                return false;
            }
            any = true;
        }
    }
    any
}

/// Note in the state of the process that cannot start (program `path`,
/// its modules `inputs`, the program first) that all it lacks is the
/// runtime. `OTW_TRACE_MODULES` says which setup would be offered.
pub fn note_missing(inputs: &[(String, PeImage)], path: &[u8], shared: &RefCell<SharedState>) {
    let modules: Vec<(&str, &PeImage)> = inputs.iter().map(|(name, image)| (name.as_str(), image)).collect();
    if !only_runtime_missing(&modules) {
        return;
    }
    let machine = inputs[0].1.machine;
    shared.borrow_mut().start.missing_runtime = Some(machine);
    if std::env::var_os("OTW_TRACE_MODULES").is_some() {
        let Some(arch) = Arch::of(machine) else { return };
        let setups = candidates(&String::from_utf8_lossy(path), arch);
        eprintln!("[module] only the Visual C++ runtime ({}) is missing; setups found: {}", arch.name(), setups.len());
        for setup in setups {
            eprintln!("[module] {}", looked_at(&setup, arch));
        }
    }
}

/// What the checks say of the setup at guest path `path`, for the trace.
fn looked_at(path: &str, arch: Arch) -> String {
    let file = crate::win32::crt::host_path(path.as_bytes())
        .filter(|host| std::fs::metadata(host).is_ok_and(|m| m.len() <= LARGEST_SETUP))
        .and_then(|host| std::fs::read(host).ok());
    let Some(file) = file else {
        return format!("{path}: not read");
    };
    let strings = PeImage::parse(file.clone()).map(|image| image.version_strings()).unwrap_or_default();
    let value = |wanted: &str| strings.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, v)| v.as_str());
    format!(
        "{path}: signed by Microsoft: {}; product {:?}, version {:?}; genuine: {}",
        microsoft_signed(&file),
        value("ProductName"),
        value("ProductVersion"),
        genuine(&file, arch)
    )
}

/// The sentence on what is missing, after the usual message.
pub fn sentence(arch: Arch) -> String {
    let page = if component(arch).is_some() { " The Components page, which opens with it ticked, can install it." } else { "" };
    format!("It is part of the Microsoft Visual C++ Redistributable ({}), which is not installed.{page}", arch.name())
}

/// Whether the user may be asked anything about the start of a process
/// with `token`: there is a desktop, it is not a service's (or one a
/// service started), it did not ask for no error boxes
/// (`error_mode`), and it is not the start made after a setup.
pub fn may_ask(desktop: bool, token: &Token, questions: &StartQuestions, error_mode: u32) -> bool {
    // LocalSystem, LocalService and NetworkService.
    let service = [18, 19, 20].iter().any(|&rid| token.user.sid == Sid::new(5, &[rid]));
    desktop && !service && !questions.unattended && !questions.asked && error_mode & SEM_FAILCRITICALERRORS == 0
}

/// Whether a file's name is one a runtime setup has, for `arch`: a first
/// sieve only.
fn setup_name(name: &str, arch: Arch) -> bool {
    let name = name.to_ascii_lowercase();
    if !(name.starts_with("vc_redist") || name.starts_with("vcredist")) || !name.ends_with(".exe") {
        return false;
    }
    let said: Vec<Arch> = [Arch::X86, Arch::X64, Arch::Arm64].into_iter().filter(|a| name.contains(&a.name().to_ascii_lowercase())).collect();
    said.is_empty() || said.contains(&arch)
}

/// The entries of the folder at guest path `folder`: (name, a folder).
fn entries(folder: &str) -> Vec<(String, bool)> {
    let Some(host) = crate::win32::crt::host_path(folder.as_bytes()) else {
        return Vec::new();
    };
    let Ok(dir) = std::fs::read_dir(host) else {
        return Vec::new();
    };
    let mut out: Vec<(String, bool)> = dir
        .take(MOST_ENTRIES)
        .filter_map(Result::ok)
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.file_type().is_ok_and(|t| t.is_dir())))
        .collect();
    out.sort();
    out
}

/// The subfolder of `folder` named `name`, whatever its case.
fn subfolder(folder: &str, name: &str) -> Option<String> {
    let found = entries(folder).into_iter().find(|(entry, dir)| *dir && entry.eq_ignore_ascii_case(name))?;
    Some(format!("{folder}\\{}", found.0))
}

/// The files that may be the runtime's setup for `arch` that came with the
/// program at guest path `program`: in its folder, `redist`, `vcredist`,
/// `_CommonRedist\vcredist\*` or `prerequisites`, in that order.
pub fn candidates(program: &str, arch: Arch) -> Vec<String> {
    let Some((folder, _)) = program.rsplit_once('\\') else {
        return Vec::new();
    };
    let mut folders = vec![String::from(folder)];
    folders.extend(subfolder(folder, "redist"));
    folders.extend(subfolder(folder, "vcredist"));
    if let Some(common) = subfolder(folder, "_CommonRedist").and_then(|c| subfolder(&c, "vcredist")) {
        folders.extend(entries(&common).into_iter().filter(|e| e.1).take(MOST_FOLDERS).map(|e| format!("{common}\\{}", e.0)));
        folders.push(common);
    }
    folders.extend(subfolder(folder, "prerequisites"));
    let mut out = Vec::new();
    for folder in folders {
        for (name, dir) in entries(&folder) {
            if !dir && setup_name(&name, arch) && out.len() < MOST_CANDIDATES {
                out.push(format!("{folder}\\{name}"));
            }
        }
    }
    out
}

/// Whether `file`'s Authenticode signature checks out against `roots`, its
/// signer is `signer` and the root it chains to is named `root…`.
fn signed_by(file: &[u8], roots: &[Vec<u8>], signer: &str, root: &str, now: i64) -> bool {
    let anchors = authenticode::anchors(roots);
    let Ok(verified) = authenticode::verify_file(file, &anchors, now) else {
        return false;
    };
    let by = pkcs7::Certificate::parse(&verified.signer).map(|c| pkcs7::simple_display(c.subject));
    // (The chain stops below the root: the last one's issuer is it.)
    let under = verified.chain.last().and_then(|der| pkcs7::Certificate::parse(der)).map(|c| pkcs7::simple_display(c.issuer));
    by.is_some_and(|by| by == signer) && under.is_some_and(|under| under.starts_with(root))
}

/// Whether version strings are those of the Visual C++ 14 (or later)
/// redistributable's setup for `arch`.
fn sets_up(strings: &[(String, String)], arch: Arch) -> bool {
    let value = |wanted: &str| strings.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, v)| v.to_ascii_lowercase());
    let product = value("ProductName").unwrap_or_default();
    let major = value("ProductVersion").and_then(|v| v.split(['.', ',']).next().and_then(|n| n.trim().parse::<u32>().ok()));
    product.contains("visual c++")
        && product.contains("redistributable")
        && product.contains(&format!("({})", arch.name().to_ascii_lowercase()))
        && major.is_some_and(|major| major >= 14)
}

/// Whether `file` is Microsoft's setup of the runtime for `arch`. Only
/// OTW's own roots count, not those added on drive C:.
pub fn genuine(file: &[u8], arch: Arch) -> bool {
    microsoft_signed(file) && PeImage::parse(file.to_vec()).is_ok_and(|image| sets_up(&image.version_strings(), arch))
}

/// Whether `file`'s signature checks out as Microsoft Corporation's under
/// one of Microsoft's roots among OTW's own.
fn microsoft_signed(file: &[u8]) -> bool {
    let roots = crate::win32::inet::tls::pem_certificates(trust::ROOTS);
    signed_by(file, &roots, "Microsoft Corporation", "Microsoft Root", crate::win32::clock::now_secs())
}

/// The Components page's row (`shell::get_started::components`) that
/// installs the runtime for `arch`, if it has one.
pub fn component(arch: Arch) -> Option<&'static str> {
    use crate::shell::get_started::components;
    match arch {
        Arch::X64 => Some(components::VC_X64),
        Arch::X86 => Some(components::VC_X86),
        Arch::Arm64 => None,
    }
}

/// The bytes of the setup at guest path `path`, when it is [`genuine`].
pub fn read_genuine(path: &str, arch: Arch) -> Option<Vec<u8>> {
    let host = crate::win32::crt::host_path(path.as_bytes())?;
    if std::fs::metadata(&host).ok()?.len() > LARGEST_SETUP {
        return None;
    }
    let file = std::fs::read(host).ok()?;
    genuine(&file, arch).then_some(file)
}

/// How the setup ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Done,
    Cancelled,
    Failed(u32),
}

/// What the setup's exit code says: 3010 and 1641 ask for a restart, 1638
/// means a newer runtime is there already.
pub fn outcome(code: u32) -> Setup {
    match code {
        0 | 1638 | 1641 | 3010 => Setup::Done,
        1223 | 1602 => Setup::Cancelled,
        code => Setup::Failed(code),
    }
}

/// What the flow needs of the system.
pub trait Host {
    /// The bytes of the setup at `path`, when it is genuine.
    fn genuine(&mut self, path: &str) -> Option<Vec<u8>>;
    /// Put the question; true when the user chose Install.
    fn ask(&mut self, title: &str, text: &str, setup: &str) -> bool;
    /// Ask to run the setup at `path` elevated (User Account Control).
    fn elevate(&mut self, path: &str) -> Option<Token>;
    /// Run the setup `file` (from `path`) elevated and wait: its exit
    /// code, or `None` when it could not be run.
    fn run(&mut self, path: &str, file: Vec<u8>, token: Token) -> Option<u32>;
    /// Start the program again as it was started.
    fn restart(&mut self);
    /// Show a message.
    fn tell(&mut self, title: &str, text: &str);
    /// No bundled setup to offer: say what is missing. (Where a page that
    /// offers the download (#3051) is opened.)
    fn without_setup(&mut self);
}

/// Offer the first genuine of the `candidates` for the program `name`, run
/// it when the user agrees, and start the program once more.
pub fn offer(host: &mut dyn Host, name: &str, arch: Arch, candidates: &[String]) {
    let Some(setup) = candidates.iter().find(|path| host.genuine(path).is_some()) else {
        return host.without_setup();
    };
    let title = format!("{name} cannot start");
    let text = format!(
        "{name} needs the Microsoft Visual C++ runtime ({}), which is not installed.\n\nInstall runs the Microsoft setup below, which came with the program, and then starts {name}.",
        arch.name()
    );
    if !host.ask(&title, &text, setup) {
        return;
    }
    let cancelled = format!("The setup of the Visual C++ runtime was cancelled, so {name} was not started.");
    let Some(token) = host.elevate(setup) else {
        return host.tell(&title, &cancelled);
    };
    // Read again: the file may have changed while the questions were up.
    let Some(file) = host.genuine(setup) else {
        return host.tell(&title, &format!("The setup of the Visual C++ runtime has changed and was not run, so {name} was not started."));
    };
    match host.run(setup, file, token).map(outcome) {
        Some(Setup::Done) => host.restart(),
        Some(Setup::Cancelled) => host.tell(&title, &cancelled),
        Some(Setup::Failed(code)) => host.tell(&title, &format!("The setup of the Visual C++ runtime failed (code {code}), so {name} was not started.")),
        None => host.tell(&title, &format!("The setup of the Visual C++ runtime could not be run, so {name} was not started.")),
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "vc_runtime_tests.rs"]
mod tests;
