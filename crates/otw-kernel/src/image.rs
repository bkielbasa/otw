//! A process image: the program and its DLLs mapped at their preferred
//! bases, their imports bound to DLL code or to system-call thunks, the
//! subsystem's extra entry points, and the command line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::fmt;

use super::{
    iat::{Iat, IatEntry, THUNK_BASE, THUNK_STRIDE},
    image_memory::ImageMemory,
    loader::{self, LoadError, MappedModule},
    pe::{ImportName, PeImage},
    syscall::{DataImport, ImportPolicy},
};

/// Where the command line string is placed in the main module's memory,
/// unless the image itself reaches that far: then it goes on the page after
/// the image.
pub const COMMAND_LINE_VA: u32 = 0x0050_0000;

/// Pseudo-DLL name of entry points implemented by the kernel itself.
pub const KERNEL_DLL: &str = "OTW_KERNEL";
/// The user-mode exception dispatcher (NTDLL's `KiUserExceptionDispatcher`):
/// faulting and raising threads continue here with an `EXCEPTION_RECORD`
/// and `CONTEXT` on their stack.
pub const EXCEPTION_DISPATCHER: &str = "KiUserExceptionDispatcher";
/// Where a thread's start routine returns to: the thread ends.
pub const THREAD_RETURN: &str = "ThreadReturn";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageError {
    ImageTooSmall(u32),
    SectionOutsideImage(String),
    IatSlotOutsideImage(u32),
    CommandLineOutsideImage,
    Loader(String),
    /// There is no memory for it (what for, said): CreateProcess fails
    /// with ERROR_NOT_ENOUGH_MEMORY, the kernel goes on (#2853).
    NoMemory(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ImageTooSmall(size) => write!(f, "SizeOfImage {size:#x} is too small"),
            Self::SectionOutsideImage(name) => {
                write!(f, "section {name} does not fit in SizeOfImage")
            }
            Self::IatSlotOutsideImage(va) => write!(f, "IAT slot {va:#010x} is unmapped"),
            Self::CommandLineOutsideImage => write!(f, "command line does not fit in memory"),
            Self::Loader(message) => write!(f, "module loader failed: {message}"),
            Self::NoMemory(message) => write!(f, "not enough memory: {message}"),
        }
    }
}

impl std::error::Error for ImageError {}

impl From<LoadError> for ImageError {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::TooLarge(..) | LoadError::NoMemory(_) => Self::NoMemory(error.to_string()),
            error => Self::Loader(error.to_string()),
        }
    }
}

/// Place the variables the subsystem exports that the program's modules
/// import (`ImportPolicy::data_import`) after the command line in the
/// main module's memory, and point their import slots, the executable's
/// and its DLLs', at them.
fn place_data_imports(
    modules: &mut [MappedModule],
    entries: &[IatEntry],
    policy: &dyn ImportPolicy,
    command_line_va: u32,
    command_line: &str,
) -> Result<(), ImageError> {
    let wanted: Vec<(&IatEntry, DataImport)> = entries
        .iter()
        .filter(|e| e.slot_va != 0)
        .filter_map(|e| policy.data_import(&e.dll, &e.name).map(|d| (e, d)))
        .collect();
    if wanted.is_empty() {
        return Ok(());
    }
    let (main, dlls) = modules.split_first_mut().ok_or(ImageError::CommandLineOutsideImage)?;
    let base = main.image.image_base;
    let pointer = if main.image.is64 { 8u32 } else { 4 };
    let narrow_line = policy.narrow(command_line);
    let mut at = (command_line_va + narrow_line.len() as u32 + 1 + 15) & !15;
    // Whether something found no memory: nothing of it is used then.
    let short = core::cell::Cell::new(false);
    let mut put = |memory: &mut ImageMemory, bytes: &[u8]| -> u32 {
        let va = at;
        let offset = (va - base) as usize;
        if memory.grow(offset + bytes.len()).and_then(|()| memory.write(offset, bytes)).is_none() {
            short.set(true);
            return va;
        }
        at = (at + bytes.len() as u32 + 15) & !15;
        va
    };
    let word = |value: u32| -> Vec<u8> { (value as u64).to_le_bytes()[..pointer as usize].to_vec() };
    let wide: Vec<u8> = command_line.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    let wide_va = put(&mut main.memory, &wide);
    type Put<'a> = &'a mut dyn FnMut(&mut ImageMemory, &[u8]) -> u32;
    let list = |memory: &mut ImageMemory, put: Put<'_>, items: &[u32]| {
        let mut bytes: Vec<u8> = items.iter().flat_map(|&item| word(item)).collect();
        bytes.extend(word(0));
        put(memory, &bytes)
    };
    // A C program's arguments, split as its run-time splits them (#756).
    let arguments = c_arguments(&command_line.encode_utf16().collect::<Vec<u16>>());
    let argument_list = |memory: &mut ImageMemory, put: Put<'_>, wide: bool| {
        let texts: Vec<u32> = arguments
            .iter()
            .map(|arg| {
                let bytes: Vec<u8> = if wide {
                    arg.iter().copied().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
                } else {
                    policy.narrow(&String::from_utf16_lossy(arg)).into_iter().chain([0]).collect()
                };
                put(memory, &bytes)
            })
            .collect();
        list(memory, put, &texts)
    };
    let program = program_of(command_line);
    let program_va = |memory: &mut ImageMemory, put: Put<'_>, wide: bool| {
        let bytes: Vec<u8> = if wide {
            program.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
        } else {
            policy.narrow(program).into_iter().chain([0]).collect()
        };
        put(memory, &bytes)
    };
    // A variable is one for the process (#2901): TDM-GCC's gcc.exe and its
    // libiconv both import `_iob`, and each had a block of its own, only the
    // last of which was the runtime's streams.
    let mut placed: Vec<(&ImportName, u32)> = Vec::new();
    for (entry, data) in wanted {
        let known = placed.iter().find(|(name, _)| **name == entry.name).map(|&(_, at)| at);
        let variable = known.unwrap_or_else(|| {
            let value = match data {
                DataImport::ProgramPath => program_va(&mut main.memory, &mut put, false),
                DataImport::WideProgramPath => program_va(&mut main.memory, &mut put, true),
                DataImport::Value(value) => value,
                DataImport::CommandLine => command_line_va,
                DataImport::WideCommandLine => wide_va,
                DataImport::Arguments => argument_list(&mut main.memory, &mut put, false),
                DataImport::WideArguments => argument_list(&mut main.memory, &mut put, true),
                DataImport::ArgumentCount => arguments.len() as u32,
                DataImport::EmptyList => list(&mut main.memory, &mut put, &[]),
                DataImport::Strings(strings) => {
                    let mut bytes = Vec::new();
                    for text in strings {
                        let at = put(&mut main.memory, &text.bytes().chain([0]).collect::<Vec<u8>>());
                        bytes.extend(word(at));
                    }
                    put(&mut main.memory, &bytes)
                }
                DataImport::Zeroed { before, size } => put(&mut main.memory, &vec![0; (before + size) as usize]) + before,
            };
            // An array (`_sys_errlist`) and a block are the variable itself;
            // the others are one value.
            let variable = if let DataImport::Strings(_) | DataImport::Zeroed { .. } = data { value } else { put(&mut main.memory, &word(value)) };
            placed.push((&entry.name, variable));
            variable
        });
        // The slot, in whichever module imports it (a DLL's as well: VLC's
        // libvlccore indexes `_sys_errlist` itself).
        let within = |module: &MappedModule| {
            let base = module.image.image_base;
            entry
                .slot_va
                .checked_sub(base)
                .map(|s| s as usize)
                .filter(|&s| s + (pointer as usize) <= (module.image.size_of_image as usize).min(module.memory.len()))
        };
        let written = if let Some(slot) = within(main) {
            main.memory.write(slot, &word(variable))
        } else if let Some((dll, slot)) = dlls.iter_mut().find_map(|m| within(m).map(|slot| (m, slot))) {
            dll.memory.write(slot, &word(variable))
        } else {
            Some(())
        };
        if written.is_none() {
            short.set(true);
        }
    }
    if short.get() {
        return Err(ImageError::NoMemory("the variables the program imports".into()));
    }
    Ok(())
}

/// The program a command line starts: its first argument, unquoted.
pub fn program_of(command_line: &str) -> &str {
    let line = command_line.trim_start();
    match line.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(""),
        None => line.split([' ', '\t']).next().unwrap_or(""),
    }
}

/// A command line split into a C program's `argv` as Microsoft's C
/// run-time start-up code does (MSVCRT, the UCRT; "Parsing C
/// command-line arguments"):
/// - `argv[0]`, the program, ends at the first space or tab outside
///   quotes; its quotes are dropped and backslashes are kept as they are.
///   It is always there, empty for an empty line.
/// - The others are separated by spaces and tabs. A quoted part keeps its
///   spaces; `2n` backslashes before a quote are `n` backslashes and the
///   quote opens or closes a quoted part, `2n + 1` of them are `n` and a
///   literal quote; backslashes elsewhere are literal. Two quotes inside a
///   quoted part are one literal quote, and the part goes on (`a"b"" c d`
///   is one argument, `ab" c d`). An unclosed quoted part runs to the end.
pub fn c_arguments(line: &[u16]) -> Vec<Vec<u16>> {
    split_arguments(line, false)
}

/// A command line split as CommandLineToArgvW does: as [`c_arguments`],
/// except that two quotes inside a quoted part are a literal quote that
/// also ends it (`a"b"" c d` is `ab"`, `c` and `d`).
pub fn shell_arguments(line: &[u16]) -> Vec<Vec<u16>> {
    split_arguments(line, true)
}

fn split_arguments(line: &[u16], pair_closes: bool) -> Vec<Vec<u16>> {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let blank = |c: u16| c == u16::from(b' ') || c == u16::from(b'\t');
    let mut args = Vec::new();
    // argv[0]: quotes only group.
    let mut i = 0;
    let mut program = Vec::new();
    let mut quoted = false;
    while i < line.len() && (quoted || !blank(line[i])) {
        if line[i] == QUOTE {
            quoted = !quoted;
        } else {
            program.push(line[i]);
        }
        i += 1;
    }
    args.push(program);
    loop {
        while i < line.len() && blank(line[i]) {
            i += 1;
        }
        if i >= line.len() {
            break;
        }
        let mut arg = Vec::new();
        let mut quoted = false;
        while i < line.len() && (quoted || !blank(line[i])) {
            match line[i] {
                BACKSLASH => {
                    let start = i;
                    while i < line.len() && line[i] == BACKSLASH {
                        i += 1;
                    }
                    let n = i - start;
                    if line.get(i) == Some(&QUOTE) {
                        arg.extend(core::iter::repeat_n(BACKSLASH, n / 2));
                        if n % 2 == 1 {
                            arg.push(QUOTE);
                            i += 1;
                        }
                    } else {
                        arg.extend(core::iter::repeat_n(BACKSLASH, n));
                    }
                }
                QUOTE if quoted && line.get(i + 1) == Some(&QUOTE) => {
                    arg.push(QUOTE);
                    i += 2;
                    if pair_closes {
                        quoted = false;
                    }
                }
                QUOTE => {
                    quoted = !quoted;
                    i += 1;
                }
                c => {
                    arg.push(c);
                    i += 1;
                }
            }
        }
        args.push(arg);
    }
    args
}

pub struct Image {
    /// Module zero is the executable that starts execution.
    pub modules: Vec<MappedModule>,
    pub iat: Iat,
    /// The command line in its narrow form (`ImportPolicy::narrow`: the
    /// code page), as GetCommandLineA gives it.
    pub command_line_va: u32,
    /// The command line whole, as GetCommandLineW gives it (#726).
    pub command_line: String,
}

impl Image {
    /// Map `inputs` (executable first), bind imports with `policy`, add a
    /// thunk for each subsystem entry point `(dll, name)`, and place the
    /// command line.
    pub fn load(
        inputs: Vec<(String, PeImage)>,
        command_line: &str,
        policy: &dyn ImportPolicy,
        entry_points: &[(String, String)],
    ) -> Result<Self, ImageError> {
        let result = loader::load(inputs, policy)?;
        let mut modules = result.modules;
        let image_base = modules[0].image.image_base;
        let image_end = image_base as usize + modules[0].memory.len();
        let command_line_va = (COMMAND_LINE_VA as usize).max((image_end + 0xFFF) & !0xFFF) as u32;
        let cmd_offset = command_line_va
            .checked_sub(image_base)
            .ok_or(ImageError::CommandLineOutsideImage)? as usize;
        // The narrow form (the code page's: a best fit or '?' for what it lacks),
        // as a program's GetCommandLineA and `_acmdln` read it; the wide
        // form is the line whole (#726).
        let narrow = policy.narrow(command_line);
        let memory = &mut modules[0].memory;
        memory
            .grow(cmd_offset + narrow.len() + 1)
            .and_then(|()| memory.write(cmd_offset, &narrow))
            .and_then(|()| memory.write(cmd_offset + narrow.len(), &[0]))
            .ok_or_else(|| ImageError::NoMemory("the command line".into()))?;

        let mut entries = result.iat.entries.clone();
        place_data_imports(&mut modules, &entries, policy, command_line_va, command_line)?;
        // What the starting process is made with besides, read from the
        // modules' files now, while the start can fail.
        crate::tls_templates::of_modules(&modules, |_, _| {});
        for module in &modules {
            loader::tls_callbacks(module);
            if module.memory.missed() {
                return Err(ImageError::NoMemory(format!("no room for a part of {}", module.name)));
            }
        }
        let kernel_entries = [
            (KERNEL_DLL.to_string(), EXCEPTION_DISPATCHER.to_string()),
            (KERNEL_DLL.to_string(), THREAD_RETURN.to_string()),
        ];
        for (dll, name) in entry_points.iter().chain(&kernel_entries) {
            let thunk_va = THUNK_BASE.wrapping_add(entries.len() as u32 * THUNK_STRIDE);
            entries.push(IatEntry {
                dll: dll.clone(),
                name: ImportName::ByName(name.clone()),
                slot_va: 0,
                thunk_va,
            });
        }
        Ok(Self {
            modules,
            iat: Iat::from_entries(entries),
            command_line_va,
            command_line: command_line.to_owned(),
        })
    }

    /// The executable.
    pub fn main(&self) -> &PeImage {
        &self.modules[0].image
    }

    /// Let go of what was needed to make the process: its modules as laid
    /// out, their files, and their import and export tables. What is left
    /// of each is its name and its header's numbers. The process has its
    /// pages (#2853: 720 MiB for each of an Electron program's processes).
    pub fn let_go(&mut self) {
        for module in &mut self.modules {
            module.memory = Default::default();
            module.image.bytes = Default::default();
            module.image.parts = None;
            module.image.sections = Vec::new();
            module.image.imports = Vec::new();
            module.image.export_directory = None;
        }
    }

    /// Thunk address of an entry point.
    pub fn entry_point(&self, dll: &str, name: &str) -> Option<u32> {
        self.iat
            .entries
            .iter()
            .find(|entry| {
                entry.slot_va == 0 && entry.dll == dll && entry.name.as_str() == Some(name)
            })
            .map(|entry| entry.thunk_va)
    }

    pub fn read_u32(&self, va: u32) -> Option<u32> {
        for module in &self.modules {
            let offset = va.checked_sub(module.image.image_base)? as usize;
            if let Some(value) = module.memory.number(offset, 4) {
                return Some(value as u32);
            }
        }
        None
    }

    pub fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        for module in &mut self.modules {
            let offset = va.checked_sub(module.image.image_base)? as usize;
            if module.memory.write(offset, &value.to_le_bytes()).is_some() {
                return Some(());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    struct Variables;

    impl ImportPolicy for Variables {
        fn prefers_subsystem(&self, _dll: &str, _name: &ImportName) -> bool {
            false
        }
        fn data_import(&self, dll: &str, name: &ImportName) -> Option<DataImport> {
            if dll != "MSVCRT.dll" {
                return None;
            }
            match name.as_str()? {
                "_acmdln" => Some(DataImport::CommandLine),
                "_wcmdln" => Some(DataImport::WideCommandLine),
                "__argv" => Some(DataImport::Arguments),
                "__argc" => Some(DataImport::ArgumentCount),
                "__wargv" => Some(DataImport::WideArguments),
                "_wpgmptr" => Some(DataImport::WideProgramPath),
                "_sys_errlist" => Some(DataImport::Strings(&["No error", "Operation not permitted"])),
                "_sys_nerr" => Some(DataImport::Value(2)),
                "_pgmptr" => Some(DataImport::ProgramPath),
                "_mbctype" => Some(DataImport::Zeroed { before: 8, size: 257 }),
                _ => None,
            }
        }

        /// A code page of ASCII alone: '?' for any other character.
        fn narrow(&self, text: &str) -> Vec<u8> {
            text.chars().map(|c| if c.is_ascii() { c as u8 } else { b'?' }).collect()
        }
    }

    fn read(memory: &[u8], base: u32, va: u32) -> u32 {
        let at = (va - base) as usize;
        u32::from_le_bytes(memory[at..at + 4].try_into().unwrap())
    }

    /// The bytes of a module's memory.
    fn bytes_of(memory: &ImageMemory) -> Vec<u8> {
        memory.read(0, memory.len()).unwrap()
    }

    #[test]
    fn data_imports_point_at_their_variables() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../binaries/guests/HELLO.EXE")).unwrap();
        let image = PeImage::parse(bytes).unwrap();
        let memory = ImageMemory::of("HELLO.EXE", &image).unwrap();
        let base = image.image_base;
        let mut main = MappedModule { name: "HELLO.EXE".into(), image, memory };
        let entry = |name: &str, slot: u32, thunk: u32| IatEntry {
            dll: "MSVCRT.dll".into(),
            name: ImportName::ByName(name.into()),
            slot_va: base + slot,
            thunk_va: thunk,
        };
        let entries = [
            entry("_acmdln", 0x100, 1),
            entry("_wcmdln", 0x104, 2),
            entry("__argv", 0x108, 3),
            entry("__argc", 0x10C, 4),
            entry("printf", 0x110, 5),
            entry("_wpgmptr", 0x114, 6),
            entry("_mbctype", 0x118, 7),
        ];
        let command_line_va = base + main.memory.len() as u32;
        let text = "\"C:\\SETUP.EXE\" /S";
        main.memory.grow(main.memory.len() + text.len() + 1).unwrap();
        let function_slot = read(&bytes_of(&main.memory), base, base + 0x110);
        place_data_imports(std::slice::from_mut(&mut main), &entries, &Variables, command_line_va, text).unwrap();
        let m = &bytes_of(&main.memory);
        assert_eq!(read(m, base, read(m, base, base + 0x100)), command_line_va);
        let wide = read(m, base, read(m, base, base + 0x104));
        let at = (wide - base) as usize;
        let units: Vec<u16> = m[at..at + 2 * text.len()].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), text);
        // `__argv` and `__argc`: the line split as a C program's run-time
        // splits it (#756).
        let argv = read(m, base, read(m, base, base + 0x108));
        let narrow = |va: u32| {
            let at = (va - base) as usize;
            m[at..].split(|&b| b == 0).next().unwrap().to_vec()
        };
        assert_eq!(narrow(read(m, base, argv)), b"C:\\SETUP.EXE");
        assert_eq!(narrow(read(m, base, argv + 4)), b"/S");
        assert_eq!(read(m, base, argv + 8), 0);
        assert_eq!(read(m, base, read(m, base, base + 0x10C)), 2);
        // The program's path, without its quotes.
        let program = read(m, base, read(m, base, base + 0x114));
        let at = (program - base) as usize;
        let units: Vec<u16> = m[at..at + 2 * 13].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&units).unwrap(), "C:\\SETUP.EXE\0");
        assert_eq!(program_of("C:\\A.EXE -x"), "C:\\A.EXE");
        // A function keeps its slot.
        assert_eq!(read(m, base, base + 0x110), function_slot);
        // A block for the subsystem to fill in: the slot points past the
        // room in front of it, all of it zero and inside the image's
        // memory.
        let block = read(m, base, base + 0x118);
        let at = (block - base) as usize;
        assert!(at >= 8 && m.len() >= at + 257);
        assert!(m[at - 8..at + 257].iter().all(|&b| b == 0));
        assert!(block > program, "after what was placed before it");
    }

    /// A program and a DLL of its that import a variable get the same one
    /// (#2901: gcc.exe and libiconv both import `_iob`).
    #[test]
    fn a_variable_two_modules_import_is_one_variable() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../binaries/guests/HELLO.EXE")).unwrap();
        let image = PeImage::parse(bytes).unwrap();
        let memory = ImageMemory::of("HELLO.EXE", &image).unwrap();
        let base = image.image_base;
        let mut main = MappedModule { name: "HELLO.EXE".into(), image, memory };
        let entry = |dll: &str, name: &str, slot: u32| IatEntry {
            dll: dll.into(),
            name: ImportName::ByName(name.into()),
            slot_va: base + slot,
            thunk_va: 0,
        };
        let entries = [
            entry("MSVCRT.dll", "_mbctype", 0x100),
            entry("MSVCRT.dll", "_sys_nerr", 0x104),
            entry("MSVCRT.dll", "_mbctype", 0x108),
            entry("MSVCRT.dll", "_sys_nerr", 0x10C),
        ];
        let command_line_va = base + main.memory.len() as u32;
        main.memory.grow(main.memory.len() + 2).unwrap();
        place_data_imports(std::slice::from_mut(&mut main), &entries, &Variables, command_line_va, "a").unwrap();
        let m = &bytes_of(&main.memory);
        let slot = |at: u32| read(m, base, base + at);
        assert_eq!(slot(0x100), slot(0x108));
        assert_eq!(slot(0x104), slot(0x10C));
        assert_ne!(slot(0x100), slot(0x104));
    }

    /// The command line is kept whole for the wide (UTF-16) readers and in
    /// the code page's form for the narrow ones (#726): a path argument
    /// with characters the code page lacks reaches a W program whole.
    #[test]
    fn the_command_line_is_whole_in_utf16_and_in_the_code_page_narrow() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../binaries/guests/HELLO.EXE")).unwrap();
        let image = PeImage::parse(bytes).unwrap();
        let line = "\"C:\\Żółw\\app.exe\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\"";
        let loaded = Image::load(vec![("HELLO.EXE".into(), image)], line, &Variables, &[]).unwrap();
        assert_eq!(loaded.command_line, line, "whole, for GetCommandLineW");
        let main = &loaded.modules[0];
        let at = (loaded.command_line_va - main.image.image_base) as usize;
        let memory = bytes_of(&main.memory);
        let narrow = memory[at..].split(|&b| b == 0).next().unwrap();
        assert_eq!(narrow, b"\"C:\\???w\\app.exe\" \"C:\\Dane\\Za???? ?? ?.txt\"", "the code page's form at the narrow pointer");

        // The variables: `_wcmdln` whole, `_acmdln` and `_pgmptr` narrow.
        let memory = ImageMemory::of("HELLO.EXE", &main.image).unwrap();
        let base = main.image.image_base;
        let mut main = MappedModule { name: "HELLO.EXE".into(), image: main.image.clone(), memory };
        let entry = |name: &str, slot: u32, thunk: u32| IatEntry { dll: "MSVCRT.dll".into(), name: ImportName::ByName(name.into()), slot_va: base + slot, thunk_va: thunk };
        let entries = [entry("_wcmdln", 0x104, 2), entry("_pgmptr", 0x108, 3), entry("_wpgmptr", 0x10C, 4), entry("__wargv", 0x110, 5), entry("__argv", 0x114, 6)];
        let command_line_va = base + main.memory.len() as u32;
        main.memory.grow(main.memory.len() + 0x100).unwrap();
        place_data_imports(std::slice::from_mut(&mut main), &entries, &Variables, command_line_va, line).unwrap();
        let m = &bytes_of(&main.memory);
        let wide = |va: u32| {
            let at = (va - base) as usize;
            let units: Vec<u16> = m[at..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
            String::from_utf16(&units).unwrap()
        };
        assert_eq!(wide(read(m, base, read(m, base, base + 0x104))), line);
        assert_eq!(wide(read(m, base, read(m, base, base + 0x10C))), "C:\\Żółw\\app.exe");
        let program = (read(m, base, read(m, base, base + 0x108)) - base) as usize;
        assert_eq!(m[program..].split(|&b| b == 0).next().unwrap(), b"C:\\???w\\app.exe");
        // `__wargv`: each argument whole; `__argv`: each in the code page.
        let wargv = read(m, base, read(m, base, base + 0x110));
        assert_eq!(wide(read(m, base, wargv)), "C:\\Żółw\\app.exe");
        assert_eq!(wide(read(m, base, wargv + 4)), "C:\\Dane\\Zażółć 漢字 🐢.txt");
        assert_eq!(read(m, base, wargv + 8), 0);
        let argv = read(m, base, read(m, base, base + 0x114));
        let second = (read(m, base, argv + 4) - base) as usize;
        assert_eq!(m[second..].split(|&b| b == 0).next().unwrap(), b"C:\\Dane\\Za???? ?? ?.txt");
    }

    /// The command line goes after the image, which grows by what it needs:
    /// doubled, as a list grows, the 240 MiB image of an Electron program
    /// asked for 480 MiB more (#2853).
    #[test]
    fn an_image_grows_by_what_its_command_line_needs() {
        let file = crate::pe::testing::big(crate::pe::testing::pe(true, false, &[("MSVCRT.dll", &["_acmdln"])], &[]), 0x20_0000);
        let image = PeImage::parse(file).unwrap();
        let size = image.size_of_image as usize;
        let loaded = Image::load(vec![("BIG.EXE".into(), image)], "BIG.EXE --type=renderer", &Variables, &[]).unwrap();
        let memory = &loaded.modules[0].memory;
        assert!(memory.len() > size, "the command line is after it");
        assert!(memory.own_bytes() <= size + 0x2_0000, "{:#x} for {size:#x}", memory.own_bytes());
    }

    fn split(line: &str, shell: bool) -> Vec<String> {
        let units: Vec<u16> = line.encode_utf16().collect();
        let args = if shell { shell_arguments(&units) } else { c_arguments(&units) };
        args.iter().map(|a| String::from_utf16(a).unwrap()).collect()
    }

    /// The table of Microsoft's "Parsing C command-line arguments": what
    /// MSVCRT's and the UCRT's start-up code give `main` (#756).
    #[test]
    fn a_c_programs_arguments_split_as_microsofts_run_time_splits_them() {
        let cases: [(&str, &[&str]); 6] = [
            (r#""a b c" d e"#, &["a b c", "d", "e"]),
            (r#""ab\"c" "\\" d"#, &["ab\"c", "\\", "d"]),
            (r#"a\\\b d"e f"g h"#, &["a\\\\\\b", "de fg", "h"]),
            (r#"a\\\"b c d"#, &["a\\\"b", "c", "d"]),
            (r#"a\\\\"b c" d e"#, &["a\\\\b c", "d", "e"]),
            (r#"a"b"" c d"#, &["ab\" c d"]),
        ];
        for (line, want) in cases {
            let args = split(&format!("app.exe {line}"), false);
            assert_eq!(args[0], "app.exe");
            assert_eq!(&args[1..], want, "{line}");
        }
        // argv[0], the program: quotes group, backslashes are as they are.
        assert_eq!(split(r#""C:\Program Files\app\" x"#, false), ["C:\\Program Files\\app\\", "x"]);
        assert_eq!(split(r#"C:\a"b c"\d.exe  "y z"	w"#, false), ["C:\\ab c\\d.exe", "y z", "w"]);
        // It is always there; trailing blanks make no argument; an empty
        // quoted part is an empty argument; an unclosed one runs on.
        assert_eq!(split("", false), [""]);
        assert_eq!(split("app.exe  ", false), ["app.exe"]);
        assert_eq!(split(r#"app.exe "" x"#, false), ["app.exe", "", "x"]);
        assert_eq!(split(r#"app.exe "a b"#, false), ["app.exe", "a b"]);
    }

    /// CommandLineToArgvW differs in one rule: two quotes inside a quoted
    /// part are a quote that ends it.
    #[test]
    fn command_line_to_argv_w_ends_a_quoted_part_at_two_quotes() {
        assert_eq!(split(r#"app.exe a"b"" c d"#, true), ["app.exe", "ab\"", "c", "d"]);
        assert_eq!(split(r#"app.exe a"b"" c d"#, false), ["app.exe", "ab\" c d"]);
        assert_eq!(split(r#""C:\x y\app.exe" "a b" c\"d"#, true), ["C:\\x y\\app.exe", "a b", "c\"d"]);
    }

    #[test]
    fn a_dlls_data_imports_point_at_their_variables_too() {
        // VLC's libvlccore (a DLL the executable imports) reads
        // `_sys_nerr` and indexes `_sys_errlist` for its error messages
        // (#158): its slots held thunks, code read as a count of millions
        // and a list of pointers, and a large errno faulted.
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../binaries/guests/HELLO.EXE")).unwrap();
        let image = PeImage::parse(bytes.clone()).unwrap();
        let memory = ImageMemory::of("HELLO.EXE", &image).unwrap();
        let base = image.image_base;
        let main = MappedModule { name: "HELLO.EXE".into(), image, memory: memory.clone() };
        // The same image as a DLL far above the executable.
        let dll_base = base + 0x0100_0000;
        let mut dll_image = PeImage::parse(bytes).unwrap();
        dll_image.image_base = dll_base;
        let dll = MappedModule { name: "LIBVLCCORE.DLL".into(), image: dll_image, memory };
        let entry = |name: &str, slot_va: u32, thunk: u32| IatEntry {
            dll: "MSVCRT.dll".into(),
            name: ImportName::ByName(name.into()),
            slot_va,
            thunk_va: thunk,
        };
        let entries = [entry("_sys_errlist", dll_base + 0x100, 1), entry("_sys_nerr", dll_base + 0x104, 2), entry("printf", dll_base + 0x108, 3)];
        let mut modules = vec![main, dll];
        let command_line_va = base + modules[0].memory.len() as u32;
        let text = "VLC.EXE";
        let end = modules[0].memory.len() + text.len() + 1;
        modules[0].memory.grow(end).unwrap();
        let function_slot = read(&bytes_of(&modules[1].memory), dll_base, dll_base + 0x108);
        place_data_imports(&mut modules, &entries, &Variables, command_line_va, text).unwrap();
        let (m, d) = (&bytes_of(&modules[0].memory), &bytes_of(&modules[1].memory));
        // The variables live with the executable; the DLL's slots point there.
        let count = read(d, dll_base, dll_base + 0x104);
        assert_eq!(read(m, base, count), 2);
        // `char *_sys_errlist[]`: the slot points at the array itself.
        let list = read(d, dll_base, dll_base + 0x100);
        let message = |index: u32| {
            let at = (read(m, base, list + 4 * index) - base) as usize;
            m[at..].split(|&b| b == 0).next().unwrap().to_vec()
        };
        assert_eq!(message(0), b"No error");
        assert_eq!(message(1), b"Operation not permitted");
        assert_eq!(read(d, dll_base, dll_base + 0x108), function_slot, "a function keeps its slot");
    }
}
