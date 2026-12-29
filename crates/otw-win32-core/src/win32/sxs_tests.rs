//! Side-by-side assemblies as Windows finds them (#2653): the kept lines of
//! `sxs2653.c` done again, in both widths. The programs that import from
//! an assembly are started in the VM's tests (`vm_sxs_tests.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::testing::{cases, has, lines, needs, Folder};
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::crt::TestDir;
use crate::win32::module;

/// The files of what the program `app\NAME` depends on.
fn program_files(folder: &Folder, name: &str) -> Option<Files> {
    let host = folder.host(&format!("app\\{name}"));
    let image = PeImage::parse(std::fs::read(&host).unwrap()).unwrap();
    let files = of_program(&image, &host);
    let refused = refused(&std::fs::read(&host).unwrap(), image.is64, &host);
    assert_eq!(refused, files.is_none().then_some(14001), "CreateProcess says the same");
    files
}

/// Where the program finds leaf.dll, as the probe says it.
fn leaf(folder: &Folder, name: &str) -> String {
    match program_files(folder, name) {
        None => "CreateProcess 14001".to_string(),
        Some(files) => {
            let found = files.find("leaf.dll");
            Context::new(files, b"~\\app\\imp.exe").whole(found).expect("leaf.dll listed")
        }
    }
}

/// The places the probe puts asm.x in, in its order.
const PLACES: [&str; 16] = [
    "en-US\\asm.x.dll",
    "en-US\\asm.x.manifest",
    "en-US\\asm.x\\asm.x.dll",
    "en-US\\asm.x\\asm.x.manifest",
    "en\\asm.x.manifest",
    "en\\asm.x\\asm.x.manifest",
    "asm.x.dll",
    "asm.x.manifest",
    "asm.x\\asm.x.dll",
    "asm.x\\asm.x.manifest",
    "bin\\asm.x.dll",
    "bin\\asm.x.manifest",
    "bin\\asm.x\\asm.x.dll",
    "bin\\asm.x\\asm.x.manifest",
    "lib\\two\\asm.x.manifest",
    "bin\\en-US\\asm.x.manifest",
];

const PROBING: &str = "<configuration><windows><assemblyBinding xmlns='urn:schemas-microsoft-com:asm.v1'><probing privatePath=";

fn config(folders: &str) -> String {
    if folders.starts_with('<') { folders.to_string() } else { format!("{PROBING}{folders}/></assemblyBinding></windows></configuration>") }
}

#[test]
fn an_assembly_is_found_where_windows_finds_it() {
    for is64 in [true, false] {
        for line in lines().filter(|line| line[0] == "place") {
            let &[_, language, order, alone] = line.as_slice() else { panic!("{line:?}") };
            let (asked, own) = match language {
                "enus" => (" language='en-US'", " language='en-US'"),
                "star" => (" language='*'", ""),
                "starus" => (" language='*'", " language='en-US'"),
                "staren" => (" language='*'", " language='en'"),
                "neutral" => (" language='neutral'", ""),
                _ => ("", ""),
            };
            let numbers = |list: &str| -> Vec<usize> { list.split(',').filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect() };
            let there = if language == "probing" { 0..PLACES.len() } else { 0..10 };
            let root = TestDir::new(&format!("sxs-place-{language}-{is64}"));
            // The place found, of those in `places`.
            let find = |places: &[usize]| -> Option<usize> {
                let _ = std::fs::remove_dir_all(&*root);
                let mut folder = Folder::new(&root, is64);
                folder.text("app\\dyn.exe.manifest", &format!("{{assembly}}{{app}}{}</assembly>", needs(&format!("{{x}}{asked}"))));
                if language == "probing" {
                    folder.text("app\\dyn.exe.config", &config("'bin;lib\\two'"));
                }
                for &index in places {
                    let path = format!("app\\{}", PLACES[index]);
                    let text = has(&format!("{{x}}{own}"), &["leaf.dll", &format!("m{index}.dll")]);
                    if path.ends_with(".dll") {
                        folder.leaf(&path);
                        folder.embed(&path, 1, &text);
                    } else {
                        folder.text(&path, &text);
                    }
                }
                let files = program_files(&folder, "dyn.exe")?;
                let found = places.iter().copied().find(|index| files.find(&format!("m{index}.dll")).is_some())?;
                let place = PLACES[found];
                assert_eq!(files.find("leaf.dll"), Some(format!("{}leaf.dll", &place[..place.rfind('\\').map_or(0, |end| end + 1)])));
                Some(found)
            };
            let mut left: Vec<usize> = there.clone().collect();
            let mut found = Vec::new();
            while let Some(place) = find(&left) {
                found.push(place);
                left.retain(|&index| index != place);
            }
            assert_eq!(found, numbers(order), "{language}, in turn");
            let found: Vec<usize> = there.filter(|&index| find(&[index]).is_some()).collect();
            assert_eq!(found, numbers(alone), "{language}, alone");
        }
    }
}

#[test]
fn an_assembly_is_the_one_asked_for_or_the_program_does_not_start() {
    for is64 in [true, false] {
        for line in lines().filter(|line| line[0] == "id") {
            let &[_, name, asked, own, answer] = line.as_slice() else { panic!("{line:?}") };
            let root = TestDir::new(&format!("sxs-id-{name}-{is64}"));
            let folder = Folder::new(&root, is64);
            folder.text("app\\imp.exe.manifest", &format!("{{assembly}}{{app}}{}</assembly>", needs(asked)));
            folder.text("app\\asm.x\\asm.x.manifest", &has(own, &["leaf.dll"]));
            assert_eq!(leaf(&folder, "imp.exe"), answer, "{name}");
        }
    }
}

#[test]
fn a_configuration_file_adds_folders() {
    for is64 in [true, false] {
        for line in lines().filter(|line| line[0] == "config") {
            let &[_, name, folders, answer] = line.as_slice() else { panic!("{line:?}") };
            let root = TestDir::new(&format!("sxs-config-{name}-{is64}"));
            let mut folder = Folder::new(&root.join(format!("t2653/config-{name}")), is64);
            folder.text("app\\imp.exe.manifest", "[needs x]");
            folder.text("app\\imp.exe.config", &config(folders));
            for at in ["app\\bin", "bin", "app\\lib\\two"] {
                folder.take(&["asm", at, "x"]);
            }
            // (Two folders up and down again is the case's own folder.)
            let found = leaf(&folder, "imp.exe").replace(&format!("config-{name}\\"), "~\\");
            assert_eq!(found, answer, "{name}");
        }
    }
}

/// A process's memory with room everywhere; inner.dll's DllMain loads
/// leaf.dll.
struct Roomy {
    bytes: BTreeMap<u32, u8>,
    ptr: u32,
    thread: u32,
    ctx: ApiContext,
    /// What inner.dll's DllMain got.
    loaded: Option<Result<u32, u32>>,
}

impl GuestMemory for Roomy {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.extend((va..).zip(bytes.iter().copied()));
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.ptr
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
        Some(preferred)
    }
    fn call_guest(&mut self, _func: u32, _args: &[u32]) -> Option<u32> {
        let ctx = self.ctx.clone();
        self.loaded = Some(module::load_library(&ctx, self, "leaf.dll", 0));
        Some(1)
    }
}

/// dyn.exe, started in a case's folder.
struct Dyn {
    ctx: ApiContext,
    memory: Roomy,
    /// The guest folder `~` stands for.
    folder: String,
    context: u64,
    cookies: Vec<u64>,
}

const TEXTS: u32 = 0x2_0000;

impl Dyn {
    fn start(guest: &str, host: &Folder, is64: bool) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = is64;
            shared.program_path = format!("{guest}\\app\\dyn.exe").into_bytes();
            shared.current_dir = b"C:\\cur".to_vec();
        }
        let image = PeImage::parse(std::fs::read(host.host("app\\dyn.exe")).unwrap()).unwrap();
        program_starts(&ctx, &image, format!("{guest}\\app\\dyn.exe").as_bytes());
        let memory = Roomy { bytes: BTreeMap::new(), ptr: if is64 { 8 } else { 4 }, thread: 1, ctx: ctx.clone(), loaded: None };
        Self { ctx, memory, folder: guest.to_string(), context: 0, cookies: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let args = Args::new(args.to_vec(), self.memory.ptr == 8);
        let outcome = SystemCalls::call(&self.ctx, &mut self.memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn text(&mut self, slot: u32, text: &str) -> u64 {
        let at = TEXTS + slot * 0x400;
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.memory.write_bytes(at, &units).unwrap();
        u64::from(at)
    }

    fn error(&self) -> String {
        format!("error {}", self.ctx.shared.borrow().last_error)
    }

    fn short(&self, path: &str) -> String {
        path.strip_prefix(&self.folder).map_or(path.to_string(), |rest| format!("~{rest}"))
    }

    fn module(&self, handle: u32) -> String {
        self.short(&String::from_utf8(module::module_path(&self.ctx, handle).expect("a module")).unwrap())
    }

    fn load(&mut self, name: &str, flags: u32) -> String {
        match module::load_library(&self.ctx, &mut self.memory, name, flags) {
            Ok(_) if name.ends_with(".txt") => "data".to_string(),
            Ok(handle) => self.module(handle),
            Err(error) => format!("error {error}"),
        }
    }

    /// The DLL `name`'s leaf.dll: the one its import is bound to, or its
    /// DllMain loaded.
    fn who(&mut self, name: &str) -> String {
        let of = |module: &crate::win32::LoadedModule| module.image_base;
        let Some(base) = self.ctx.modules.borrow().iter().find(|module| module.name.eq_ignore_ascii_case(name)).map(of) else {
            return "no function".to_string();
        };
        let bound = match self.memory.loaded {
            Some(loaded) if name == "inner.dll" => loaded.unwrap(),
            _ => {
                let host = crt::host_path(&module::module_path(&self.ctx, base).unwrap()).unwrap();
                let slot = PeImage::parse(std::fs::read(host).unwrap()).unwrap().imports[0].first_thunk_rva;
                self.memory.read_ptr(base + slot).unwrap() as u32 & !0xF_FFFF
            }
        };
        self.module(bound)
    }

    fn search(&mut self, path: Option<&str>, name: &str, extension: Option<&str>) -> String {
        let path = path.map_or(0, |path| self.text(0, path));
        let (name, extension) = (self.text(1, name), extension.map_or(0, |extension| self.text(2, extension)));
        let out = self.text(3, "");
        if self.call("SearchPathW", &[path, name, extension, 260, out, 0]) == 0 {
            return self.error();
        }
        let found = unicode::read_wstr_at(&mut self.memory, out);
        self.short(&String::from_utf16_lossy(&found))
    }

    fn create(&mut self, path: &str, directory: Option<&str>, resource: &str) -> String {
        let (wide, folder) = (self.memory.ptr == 8, self.folder.clone());
        let source = self.text(0, &format!("{folder}\\{path}"));
        let directory = directory.map(|directory| self.text(1, &format!("{folder}\\{directory}")));
        let resource: Option<u64> = resource.parse().ok();
        let flags = u32::from(directory.is_some()) * 4 + u32::from(resource.is_some()) * 8;
        let at = TEXTS + 0x2000;
        self.memory.write_bytes(at, &[0; 56]).unwrap();
        self.memory.write_u32(at, if wide { 56 } else { 32 }).unwrap();
        self.memory.write_u32(at + 4, flags).unwrap();
        self.memory.write_u32(at + 8, source as u32).unwrap();
        self.memory.write_u32(at + if wide { 24 } else { 16 }, directory.unwrap_or(0) as u32).unwrap();
        self.memory.write_u32(at + if wide { 32 } else { 20 }, resource.unwrap_or(0) as u32).unwrap();
        self.context = self.call("CreateActCtxW", &[u64::from(at)]);
        if self.context as u32 == u32::MAX { self.error() } else { "made".to_string() }
    }

    fn activate(&mut self, context: u64) -> String {
        let out = TEXTS + 0x2100;
        let done = self.call("ActivateActCtx", &[context, u64::from(out)]);
        if done != 0 {
            let cookie = self.memory.read_ptr(out).unwrap();
            self.cookies.push(cookie);
        }
        done.to_string()
    }

    fn step(&mut self, step: &str) -> String {
        let folder = self.folder.clone();
        match step.split(' ').collect::<Vec<_>>().as_slice() {
            ["load", name] | ["lazy", _, name] => self.load(name, 0),
            ["loadat", path, _] => self.load(&format!("{folder}\\{path}"), 0),
            ["loadx", name, flags] => self.load(name, u32::from_str_radix(flags, 16).unwrap()),
            ["who", name] => self.who(name),
            ["get", name] => {
                let name = self.text(0, name);
                match self.call("GetModuleHandleW", &[name]) {
                    0 => self.error(),
                    handle => self.module(handle as u32),
                }
            }
            ["search", name, extension] => self.search(None, name, Some(*extension).filter(|text| *text != "-")),
            ["searchin", name, path] => self.search(Some(&format!("{folder}\\{path}")), name, None),
            ["ctx", path, resource] => self.create(path, None, resource),
            ["ctxdir", path, directory] => self.create(path, Some(directory), "-"),
            ["act"] => self.activate(self.context),
            ["actnull"] => self.activate(0),
            ["deact"] => {
                let cookie = self.cookies.pop().unwrap();
                self.call("DeactivateActCtx", &[0, cookie]).to_string()
            }
            ["current"] => {
                let out = TEXTS + 0x2100;
                let done = self.call("GetCurrentActCtx", &[u64::from(out)]);
                let handle = self.memory.read_ptr(out).unwrap();
                let what = if handle == 0 { "null" } else if handle == self.context { "the context" } else { "another" };
                format!("{done} {what}")
            }
            ["release"] => {
                self.call("ReleaseActCtx", &[self.context]);
                "released".to_string()
            }
            ["thread", name] => {
                thread_created(&self.ctx, 1, 2);
                self.memory.thread = 2;
                let answer = self.load(name, 0);
                thread_exited(&self.ctx, 2);
                self.memory.thread = 1;
                answer
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_program_that_loads_and_searches_gets_what_windows_gives() {
    let drive = TestDir::drive("sxs-dyn");
    let mut wrong = Vec::new();
    for is64 in [true, false] {
        for (name, case) in cases() {
            let guest = format!("C:\\{is64}\\{name}");
            let mut folder = Folder::new(&drive.join(format!("{is64}/{name}")), is64);
            for line in case {
                if folder.take(&line) || line[1] != "dyn" {
                    continue;
                }
                let mut program = Dyn::start(&guest, &folder, is64);
                for (step, answer) in line[2].split(" ; ").zip(line[3].split(" | ")) {
                    let said = program.step(step);
                    // (A module's file name is in the spelling of the file
                    // here, of the caller on Windows.)
                    if !said.eq_ignore_ascii_case(answer) {
                        wrong.push(format!("{name} {is64}: {} at {step}: {said}, not {answer}", line[2]));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn an_assembly_windows_shares_need_not_be_there_and_a_private_copy_is_used() {
    let vc = "type='win32' name='Microsoft.VC90.CRT' version='9.0.21022.8' processorArchitecture='@' publicKeyToken='1fc8b3b9a1e18e3b'";
    let controls = "type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'";
    for is64 in [true, false] {
        let root = TestDir::new(&format!("sxs-shared-{is64}"));
        let folder = Folder::new(&root, is64);
        folder.text("app\\imp.exe.manifest", &format!("{{assembly}}{{app}}{}{}</assembly>", needs(vc), needs(controls)));
        assert_eq!(program_files(&folder, "imp.exe"), Some(Files::default()), "the usual search finds them");
        folder.text("app\\Microsoft.VC90.CRT.manifest", &has(vc, &["msvcr90.dll"]));
        folder.text("app\\Microsoft.Windows.Common-Controls.manifest", &has(controls, &["comctl32.dll"]));
        let files = program_files(&folder, "imp.exe").unwrap();
        assert_eq!(files.find("MSVCR90.dll").as_deref(), Some("MSVCR90.dll"));
        assert_eq!(files.find("comctl32.dll"), None, "OTW's own version 6");
    }
}

#[test]
fn a_dll_only_otw_has_is_not_taken_from_an_assembly() {
    let ctx = ApiContext::default();
    let files = Files(vec![("kernel32.dll".into(), String::new()), ("own.dll".into(), String::new())]);
    with(&ctx, |state| state.program = Some(Context::new(files, b"C:\\app\\app.exe")));
    assert_eq!(dll(&ctx, 1, "own").as_deref(), Some("C:\\app\\own.dll"));
    assert_eq!(dll(&ctx, 1, "kernel32.dll"), None);
    // Nor is a name that is not the listed one, though it means its file.
    for name in ["own.dll.", ".\\own.dll", "C:\\app\\own.dll"] {
        assert_eq!(dll(&ctx, 1, name), None, "{name}");
    }
}
