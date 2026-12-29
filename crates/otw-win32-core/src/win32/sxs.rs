//! Side-by-side assemblies and activation contexts (#2653): the DLLs of
//! the private assemblies a manifest depends on, found by their bare
//! names. Blender keeps its own in `blender.shared\`, named by
//! `blender.shared\blender.shared.manifest`. Measured (`sxs2653.c`,
//! testdata/sxs2653-windows.txt; the same in 32-bit and 64-bit programs):
//!
//! - A program's manifest is its first RT_MANIFEST resource numbered 1 to
//!   16, else the file `NAME.exe.manifest` beside it; a DLL's is its
//!   resource 2 alone. Its assemblies are looked for in its own folder.
//! - An assembly's manifest is the first there is of `NAME.dll` (a
//!   resource of it), `NAME.manifest`, `NAME\NAME.dll` and
//!   `NAME\NAME.manifest`; then the same in the folders the configuration
//!   file (`NAME.exe.config`, a DLL's `NAME.dll.2.config`) has in
//!   `probing privatePath`, at most nine, at most two folders up. One with
//!   a language is in that language's folder; `language="*"` is the
//!   user's, then its neutral one, then none.
//! - That first one decides: another identity than the one asked for, no
//!   whole XML, two assemblies with the same file, an assembly that is
//!   nowhere, all are ERROR_SXS_CANT_GEN_ACTCTX: CreateProcess,
//!   CreateActCtx and LoadLibrary fail with it; a DLL a program imports
//!   ends it with STATUS_SXS_CANT_GEN_ACTCTX. What an assembly depends on
//!   is looked for where it was itself, from the same folder.
//! - The files an assembly lists, and no others, are found by the name in
//!   the list (`leaf.dll`, `leaf`, not `.\leaf.dll`), before the program's
//!   folder and whatever LoadLibraryEx's flags: in the manifest's folder,
//!   and nowhere else when they are not there.
//! - The active context is asked first, then the program's. A DLL's own is
//!   active while its imports load and its DllMain runs; a new thread has
//!   its creator's.
//! - An assembly's DLL is another module than one of the same name found
//!   the usual way: each is loaded, and found by GetModuleHandle, only
//!   where the name means it.
//!
//! Not as Windows: the assemblies Windows shares (its WinSxS folder) are
//! OTW's own DLLs or files on the drive ([`shared`]); a file of a private
//! assembly named as a DLL only OTW provides (`module::subsystem_only`) is
//! not used. Windows keeps a program's context for its next start; OTW
//! reads the manifests each time.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::kernel::pe::PeImage;
use crate::kernel::resources;
use crate::kernel::sxs::{self as xml, Identity};
use crate::win32::{crt, unicode, uxtheme, ApiContext, GuestMemory, GuestMemoryAt};

/// What a manifest whose assemblies cannot be found fails with.
pub const ERROR_SXS_CANT_GEN_ACTCTX: u32 = 14001;
/// The same as the status a process ends with.
pub const STATUS_SXS_CANT_GEN_ACTCTX: u32 = 0xC015_0002;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_RESOURCE_TYPE_NOT_FOUND: u32 = 1813;
const ERROR_RESOURCE_NAME_NOT_FOUND: u32 = 1814;

/// The numbers of the manifests a program's is the first of.
const PROGRAM_MANIFESTS: std::ops::RangeInclusive<u32> = 1..=16;
/// A DLL's manifest.
const DLL_MANIFEST: std::ops::RangeInclusive<u32> = 2..=2;

/// The languages of the user's interface (OTW's is English), for an
/// assembly of `language="*"`.
const USER_LANGUAGES: [&str; 2] = ["en-US", "en"];

/// The files of the assemblies of one manifest: the names they are found
/// by, in lower case, and where each is, from the manifest's folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files(Vec<(String, String)>);

impl Files {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Where the file asked for as `name` is, from the manifest's folder,
    /// spelled as asked.
    pub fn find(&self, name: &str) -> Option<String> {
        let lower = name.to_ascii_lowercase();
        self.0.iter().find(|(listed, _)| *listed == lower).map(|(_, folder)| format!("{folder}{name}"))
    }

    /// The same for a DLL to load: a name without an extension gets one.
    pub fn find_dll(&self, name: &str) -> Option<String> {
        let last = name.rsplit(['\\', '/']).next().unwrap_or(name);
        if last.contains('.') { self.find(name) } else { self.find(&format!("{name}.dll")) }
    }
}

/// `relative` under the host's `folder`, in whatever case its names are.
pub fn file_in(folder: &Path, relative: &str) -> Option<PathBuf> {
    let mut at = folder.to_path_buf();
    for part in relative.split(['\\', '/']).filter(|part| !part.is_empty() && *part != ".") {
        if part == ".." {
            at = at.parent()?.to_path_buf();
            continue;
        }
        let there = at.join(part);
        if there.exists() {
            at = there;
            continue;
        }
        at = std::fs::read_dir(&at).ok()?.flatten().map(|entry| entry.path()).find(|path| path.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(part)))?;
    }
    at.is_file().then_some(at)
}

fn text_in(folder: &Path, relative: &str) -> Option<String> {
    Some(resources::decode_text(&std::fs::read(file_in(folder, relative)?).ok()?))
}

/// A manifest among a program file's resources, no other part of the file
/// read.
fn embedded(host: &Path, numbers: std::ops::RangeInclusive<u32>) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(host).ok()?;
    let size = file.metadata().ok()?.len();
    let small = resources::resources_only(size, &mut |offset, buffer| {
        let mut done = 0;
        if file.seek(SeekFrom::Start(offset)).is_ok() {
            while let Ok(read @ 1..) = file.read(&mut buffer[done..]) {
                done += read;
            }
        }
        done
    })?;
    resources::manifest_numbered(&PeImage::parse(small).ok()?, numbers)
}

/// The architecture of a program, as manifests name it.
fn architecture(image: &PeImage) -> &'static str {
    match (image.is_arm64(), image.is64) {
        (true, _) => "arm64",
        (_, true) => "amd64",
        _ => "x86",
    }
}

/// An assembly of those Windows shares between programs and has in its
/// WinSxS folder: Microsoft's, by its key or its name. OTW has no such
/// folder: a private copy is used if there is one, else the DLLs are found
/// the usual way, OTW's own or installed.
fn shared(identity: &Identity) -> bool {
    let name = identity.name.to_ascii_lowercase();
    let token = identity.token.as_deref().unwrap_or_default().to_ascii_lowercase();
    name.starts_with("microsoft.vc") || name.starts_with("microsoft.windows.") || matches!(token.as_str(), "6595b64144ccf1df" | "1fc8b3b9a1e18e3b" | "31bf3856ad364e35")
}

/// Common controls version 6: OTW's own, whatever lies beside the program,
/// as on Windows WinSxS's.
fn common_controls(identity: &Identity) -> bool {
    identity.name.eq_ignore_ascii_case("Microsoft.Windows.Common-Controls")
}

/// Whether an assembly that says it is `has` is the one asked for: every
/// part the same, or missing in both.
fn same(asked: &Identity, language: Option<&str>, architecture: &str, has: &Identity) -> bool {
    let part = |asked: Option<&str>, has: &Option<String>| asked.unwrap_or_default().eq_ignore_ascii_case(has.as_deref().unwrap_or_default());
    let arch = match asked.architecture.as_deref() {
        Some("*") => has.architecture.is_none() || part(Some(architecture), &has.architecture),
        asked => part(asked, &has.architecture),
    };
    let has_language = has.language.as_deref().filter(|language| !language.eq_ignore_ascii_case("neutral"));
    arch && asked.name.eq_ignore_ascii_case(&has.name)
        && part(asked.kind.as_deref(), &has.kind)
        && part(asked.version.as_deref(), &has.version)
        && part(asked.token.as_deref(), &has.token)
        && language.unwrap_or_default().eq_ignore_ascii_case(has_language.unwrap_or_default())
}

/// The folders a configuration file adds, each ending in `\`; None for one
/// Windows does not take.
fn probed(config: Option<String>) -> Option<Vec<String>> {
    let folders = config.map_or(Some(Vec::new()), |text| xml::probing(&text))?;
    if folders.len() > 9 {
        return None;
    }
    let clean = |folder: &String| {
        let folder = folder.replace('/', "\\");
        let up = folder.split('\\').filter(|part| *part == "..").count();
        (up <= 2 && !folder.contains(':') && !folder.starts_with('\\')).then(|| if folder.is_empty() { folder } else { format!("{}\\", folder.trim_end_matches('\\')) })
    };
    folders.iter().map(clean).collect()
}

/// The files of the assemblies the manifest `text` depends on, of a program
/// or DLL in `folder` with the configuration file `config`. None: one of
/// them cannot be had (ERROR_SXS_CANT_GEN_ACTCTX).
fn assemblies(text: &str, folder: &Path, config: &str, architecture: &str) -> Option<Files> {
    let manifest = xml::manifest(text)?;
    let mut files = Files::default();
    let mut pending: VecDeque<_> = manifest.dependencies.into();
    pending.retain(|dependency| !common_controls(&dependency.identity));
    if pending.is_empty() {
        return Some(files);
    }
    let mut roots = vec![String::new()];
    roots.extend(probed(text_in(folder, config))?);
    let mut seen: Vec<Identity> = Vec::new();
    while let Some(dependency) = pending.pop_front() {
        let asked = dependency.identity;
        if seen.contains(&asked) || common_controls(&asked) {
            continue;
        }
        let languages: Vec<Option<&str>> = match asked.language.as_deref() {
            Some("*") => USER_LANGUAGES.iter().map(|&language| Some(language)).chain([None]).collect(),
            Some(language) if !language.is_empty() && !language.eq_ignore_ascii_case("neutral") => vec![Some(language)],
            _ => vec![None],
        };
        let found = languages.iter().find_map(|&language| {
            let (at, text) = roots.iter().find_map(|root| {
                let at = match language {
                    Some(language) => format!("{root}{language}\\"),
                    None => root.clone(),
                };
                manifest_at(folder, &at, &asked.name)
            })?;
            Some((language, at, text))
        });
        let Some((language, at, text)) = found.filter(|_| !asked.name.is_empty()) else {
            if dependency.optional || shared(&asked) {
                continue;
            }
            return None;
        };
        let assembly = xml::manifest(&text)?;
        if assembly.identity.as_ref().is_some_and(|has| !same(&asked, language, architecture, has)) {
            return None;
        }
        let mut own = Vec::new();
        for name in assembly.files {
            let name = name.to_ascii_lowercase();
            if files.0.iter().any(|(listed, _)| *listed == name) {
                return None;
            }
            own.push((name, at.clone()));
        }
        files.0.extend(own);
        pending.extend(assembly.dependencies);
        seen.push(asked);
    }
    Some(files)
}

/// The manifest of the assembly `name` in the folder `at` of `folder`, and
/// the folder its files are in.
fn manifest_at(folder: &Path, at: &str, name: &str) -> Option<(String, String)> {
    [at.to_string(), format!("{at}{name}\\")].into_iter().find_map(|at| {
        let text = file_in(folder, &format!("{at}{name}.dll")).and_then(|host| embedded(&host, 1..=u32::from(u16::MAX))).or_else(|| text_in(folder, &format!("{at}{name}.manifest")))?;
        Some((at, text))
    })
}

/// The manifest file beside the program `host`, when the program has none
/// among its resources.
fn beside(image: &PeImage, host: &Path) -> Option<String> {
    if resources::manifest_numbered(image, PROGRAM_MANIFESTS).is_some() {
        return None;
    }
    text_in(host.parent()?, &format!("{}.manifest", host.file_name()?.to_string_lossy()))
}

/// The files of the assemblies the program `image`, read from `host`,
/// depends on. None: it cannot start.
pub fn of_program(image: &PeImage, host: &Path) -> Option<Files> {
    of_program_as(image, host, architecture(image))
}

fn of_program_as(image: &PeImage, host: &Path, architecture: &str) -> Option<Files> {
    let Some(text) = resources::manifest_numbered(image, PROGRAM_MANIFESTS).or_else(|| beside(image, host)) else {
        return Some(Files::default());
    };
    let (Some(folder), Some(name)) = (host.parent(), host.file_name()) else { return Some(Files::default()) };
    assemblies(&text, folder, &format!("{}.config", name.to_string_lossy()), architecture)
}

/// What CreateProcess fails with for the program `bytes` of the file
/// `host`, when an assembly of its manifest cannot be had. `is64`: how it
/// runs (a .NET program for any CPU as a 64-bit one).
pub fn refused(bytes: &[u8], is64: bool, host: &Path) -> Option<u32> {
    // (Its headers and resources alone: a program may be 200 MB.)
    let small = resources::resources_only(bytes.len() as u64, &mut |offset, buffer| {
        let from = bytes.get(offset as usize..).unwrap_or_default();
        let length = from.len().min(buffer.len());
        buffer[..length].copy_from_slice(&from[..length]);
        length
    })?;
    let image = PeImage::parse(small).ok()?;
    let architecture = if is64 && !image.is64 { "amd64" } else { architecture(&image) };
    of_program_as(&image, host, architecture).is_none().then_some(ERROR_SXS_CANT_GEN_ACTCTX)
}

/// The files of the assemblies the DLL `image`, read from `host`, depends
/// on: None without a manifest, or ERROR_SXS_CANT_GEN_ACTCTX. `in_parts`:
/// the image is its headers alone, and its resources are read now.
pub fn of_dll(image: &PeImage, host: &Path, in_parts: bool) -> Result<Option<Files>, u32> {
    let text = if in_parts { embedded(host, DLL_MANIFEST) } else { resources::manifest_numbered(image, DLL_MANIFEST) };
    let (Some(text), Some(folder), Some(name)) = (text, host.parent(), host.file_name()) else { return Ok(None) };
    assemblies(&text, folder, &format!("{}.2.config", name.to_string_lossy()), architecture(image)).map(Some).ok_or(ERROR_SXS_CANT_GEN_ACTCTX)
}

/// [`of_dll`] as the context of the DLL at the guest path `path`.
pub fn of_dll_at(image: &PeImage, host: &Path, path: &[u8], in_parts: bool) -> Result<Option<Arc<Context>>, u32> {
    Ok(of_dll(image, host, in_parts)?.map(|files| Context::new(files, path)))
}

/// An activation context: its files, and the guest folder they are in
/// (ending in `\`).
#[derive(Debug, Default)]
pub struct Context {
    files: Files,
    folder: Vec<u8>,
}

impl Context {
    fn new(files: Files, beside: &[u8]) -> Arc<Self> {
        let folder = beside[..beside.iter().rposition(|&b| b == b'\\').map_or(0, |end| end + 1)].to_vec();
        Arc::new(Self { files, folder })
    }

    fn whole(&self, relative: Option<String>) -> Option<String> {
        let whole = [self.folder.as_slice(), relative?.as_bytes()].concat();
        // (A folder of `probing privatePath` may start with `..`.)
        let mut parts: Vec<&str> = Vec::new();
        let whole = String::from_utf8_lossy(&whole).into_owned();
        for part in whole.split('\\') {
            if part == ".." {
                parts.pop();
            } else {
                parts.push(part);
            }
        }
        Some(parts.join("\\"))
    }
}

/// A context a thread has active: the program's handle to it, if any.
#[derive(Clone, Debug)]
struct Active {
    cookie: u32,
    handle: u32,
    context: Option<Arc<Context>>,
}

/// A process's activation contexts.
#[derive(Default)]
struct State {
    /// The program's own.
    program: Option<Arc<Context>>,
    /// Those CreateActCtx made, and how often each is held.
    made: BTreeMap<u32, (Arc<Context>, u32)>,
    handles: u32,
    cookies: u32,
    active: BTreeMap<u32, Vec<Active>>,
}

fn with<R>(ctx: &ApiContext, f: impl FnOnce(&mut State) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<State>())
}

/// The program at the guest path `path` starts: its assemblies' files are
/// found from now on, and a manifest file beside it that asks for common
/// controls version 6 gets them.
pub fn program_starts(ctx: &ApiContext, image: &PeImage, path: &[u8]) {
    let Some(host) = crt::host_path(path) else { return };
    if beside(image, &host).is_some_and(|text| uxtheme::manifest_uses_common_controls_6(&text)) {
        ctx.shared.borrow_mut().uxtheme.themed = true;
    }
    let files = of_program(image, &host).unwrap_or_default();
    if !files.is_empty() {
        with(ctx, |state| state.program = Some(Context::new(files, path)));
    }
}

/// Where `own`, or without one the active context of `thread`, or else the
/// program's has the file `name` that `find` looks up. (Asked for every
/// DLL: most programs have made no contexts.)
fn redirected(ctx: &ApiContext, thread: u32, own: Option<&Arc<Context>>, name: &str, find: impl Fn(&Files) -> Option<String>) -> Option<String> {
    if crate::win32::module::subsystem_only(name) {
        return None;
    }
    let shared = ctx.shared.borrow();
    let state = shared.ext.find::<State>();
    let active = || state?.active.get(&thread)?.last()?.context.as_ref();
    let program = state.and_then(|state| state.program.as_ref());
    let found = [own.or_else(active), program].into_iter().flatten().find_map(|context| context.whole(find(&context.files)));
    found
}

/// The guest path of the DLL `name` when it is a file of an assembly
/// active in `thread`: looked for there and nowhere else.
pub fn dll(ctx: &ApiContext, thread: u32, name: &str) -> Option<String> {
    dll_for(ctx, thread, None, name)
}

/// The same for a DLL whose own context is `own`.
pub fn dll_for(ctx: &ApiContext, thread: u32, own: Option<&Arc<Context>>, name: &str) -> Option<String> {
    redirected(ctx, thread, own, name, |files| files.find_dll(name))
}

/// The same for SearchPath, which takes the name as it is.
pub fn file(ctx: &ApiContext, thread: u32, name: &str) -> Option<String> {
    redirected(ctx, thread, None, name, |files| files.find(name))
}

fn activate(ctx: &ApiContext, thread: u32, handle: u32, context: Option<Arc<Context>>) -> u32 {
    with(ctx, |state| {
        state.cookies += 1;
        let cookie = state.cookies;
        state.active.entry(thread).or_default().push(Active { cookie, handle, context });
        cookie
    })
}

fn deactivate(ctx: &ApiContext, thread: u32, cookie: u32) {
    with(ctx, |state| {
        let Some(stack) = state.active.get_mut(&thread) else { return };
        // (Those activated after it and left go with it.)
        if let Some(at) = stack.iter().position(|active| active.cookie == cookie) {
            stack.truncate(at);
        }
        if stack.is_empty() {
            state.active.remove(&thread);
        }
    });
}

/// A DLL is being loaded in `thread`: its own context is what its imports
/// and its DllMain go by, until [`dll_loaded`] with the number this gives.
pub fn dll_loads(ctx: &ApiContext, thread: u32, own: Arc<Context>) -> u32 {
    activate(ctx, thread, 0, Some(own))
}

pub fn dll_loaded(ctx: &ApiContext, thread: u32, cookie: u32) {
    deactivate(ctx, thread, cookie);
}

/// `created` starts with the context active in `thread`.
pub fn thread_created(ctx: &ApiContext, thread: u32, created: u32) {
    let active = || ctx.shared.borrow().ext.find::<State>()?.active.get(&thread)?.last().cloned();
    if let Some(active) = active() {
        activate(ctx, created, active.handle, active.context);
    }
}

pub fn thread_exited(ctx: &ApiContext, thread: u32) {
    if let Some(state) = ctx.shared.borrow_mut().ext.find_mut::<State>() {
        state.active.remove(&thread);
    }
}

/// The first handle CreateActCtx gives.
pub const FIRST_HANDLE: u32 = 0x7A70_0001;

/// The guest folder's file an ACTCTX's manifest is taken to lie beside,
/// and the manifest.
struct Asked {
    beside: Vec<u8>,
    text: String,
    /// The configuration file its assemblies' folders come from.
    config: String,
}

/// What an ACTCTX names: a resource of a loaded module
/// (ACTCTX_FLAG_HMODULE_VALID), a resource of a PE file, or a manifest
/// file. `wide` for CreateActCtxW.
fn asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, actctx: u64, wide: bool) -> Result<Asked, u32> {
    const ASSEMBLY_DIRECTORY_VALID: u32 = 0x4;
    const RESOURCE_NAME_VALID: u32 = 0x8;
    const HMODULE_VALID: u32 = 0x80;
    let x64 = ctx.shared.borrow().x64;
    // ACTCTX's pointers whole (lpSource at 8 in both layouts,
    // lpAssemblyDirectory at 16 or 24, lpResourceName at 20 or 32, hModule
    // at 28 or 48): a 64-bit program's may be above 4 GiB (#2085).
    let flags = memory.read_u32_at(actctx + 4).ok_or(ERROR_FILE_NOT_FOUND)?;
    let pointer = |memory: &mut dyn GuestMemory, flag: u32, offset32: u64, offset64: u64| -> u64 {
        if flag != 0 && flags & flag == 0 {
            0
        } else if x64 {
            memory.read_u64_at(actctx + offset64).unwrap_or(0)
        } else {
            u64::from(memory.read_u32_at(actctx + offset32).unwrap_or(0))
        }
    };
    let source = pointer(memory, 0, 8, 8);
    let directory = pointer(memory, ASSEMBLY_DIRECTORY_VALID, 16, 24);
    let resource = pointer(memory, RESOURCE_NAME_VALID, 20, 32);
    // (A module handle: OTW's own number, under 4 GiB.)
    let module = pointer(memory, HMODULE_VALID, 28, 48) as u32;
    // (Paths: UTF-8, whole from a W caller, #706.)
    let path = |memory: &mut dyn GuestMemory, at: u64| {
        let path = if wide { crt::wide_path(&unicode::read_wstr_at(memory, at)) } else { crt::read_path_at(ctx, memory, at) };
        crt::absolute(ctx, &path)
    };
    let directory = (directory != 0).then(|| [path(memory, directory), b"\\".to_vec()].concat());
    // Numbered resources only (a manifest is #1, #2 or WinForms' #101).
    let id = (resource != 0 && resource < 0x10000).then_some(resource as u32);
    let (at, text) = if module != 0 {
        use crate::win32::user::{find_resource, ResName};
        let (va, size) = find_resource(memory, module, &ResName::Id(24), &ResName::Id(id.unwrap_or(1))).ok_or(ERROR_RESOURCE_NAME_NOT_FOUND)?;
        let data = memory.read_bytes(va, size.min(1 << 20) as usize).ok_or(ERROR_RESOURCE_NAME_NOT_FOUND)?;
        let at = crate::win32::module::module_path(ctx, module).unwrap_or_else(|| ctx.shared.borrow().program_path.clone());
        (at, resources::decode_text(&data))
    } else {
        if source == 0 {
            return Err(ERROR_FILE_NOT_FOUND);
        }
        let at = path(memory, source);
        let host = crt::resolve(ctx, &at, crate::win32::security::FileOp::Read)?;
        let bytes = std::fs::read(&host).map_err(|_| ERROR_FILE_NOT_FOUND)?;
        let text = if bytes.starts_with(b"MZ") {
            let id = id.ok_or(ERROR_RESOURCE_TYPE_NOT_FOUND)?;
            let image = PeImage::parse(bytes).map_err(|_| ERROR_RESOURCE_TYPE_NOT_FOUND)?;
            resources::manifest_numbered(&image, id..=id).ok_or(ERROR_RESOURCE_NAME_NOT_FOUND)?
        } else {
            resources::decode_text(&bytes)
        };
        (at, text)
    };
    let name = String::from_utf8_lossy(at.rsplit(|&b| b == b'\\').next().unwrap_or_default()).into_owned();
    let config = match id {
        Some(id) if id != 1 => format!("{name}.{id}.config"),
        _ => format!("{}.config", name.strip_suffix(".manifest").unwrap_or(&name)),
    };
    Ok(Asked { beside: directory.unwrap_or(at), text, config })
}

/// CreateActCtx: a handle, or the error. One whose manifest names common
/// controls version 6 themes the program from now on.
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, actctx: u64, wide: bool) -> Result<u32, u32> {
    let asked = asked(ctx, memory, actctx, wide)?;
    let architecture = {
        let shared = ctx.shared.borrow();
        if shared.arm64 { "arm64" } else if shared.x64 { "amd64" } else { "x86" }
    };
    let folder = asked.beside[..asked.beside.iter().rposition(|&b| b == b'\\').map_or(0, |end| end + 1)].to_vec();
    let host = crt::host_path(&folder).unwrap_or_default();
    let files = assemblies(&asked.text, &host, &asked.config, architecture).ok_or(ERROR_SXS_CANT_GEN_ACTCTX)?;
    if uxtheme::manifest_uses_common_controls_6(&asked.text) {
        ctx.shared.borrow_mut().uxtheme.themed = true;
    }
    Ok(with(ctx, |state| {
        let handle = FIRST_HANDLE + state.handles;
        state.handles += 1;
        state.made.insert(handle, (Context::new(files, &asked.beside), 1));
        handle
    }))
}

/// The functions of activation contexts: `args` as the program gave them,
/// `whole` their pointers whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let whole = |index| crate::win32::x64::whole_arg(ctx, args, index);
    let thread = memory.current_thread();
    let fail = |error: u32, value: u32| {
        ctx.shared.borrow_mut().last_error = error;
        value
    };
    match name {
        "CreateActCtxW" | "CreateActCtxA" => create(ctx, memory, whole(0), name.ends_with('W')).unwrap_or_else(|error| fail(error, u32::MAX)),
        // (No context: the program's own alone.)
        "ActivateActCtx" => {
            let context = with(ctx, |state| state.made.get(&args[0]).map(|(context, _)| context.clone()));
            if context.is_none() && args[0] != 0 {
                return fail(ERROR_INVALID_HANDLE, 0);
            }
            let cookie = activate(ctx, thread, args[0], context);
            if whole(1) != 0 {
                let _ = memory.write_ptr_at(whole(1), u64::from(cookie));
            }
            1
        }
        "DeactivateActCtx" => {
            deactivate(ctx, thread, args[1]);
            1
        }
        "GetCurrentActCtx" => {
            let handle = with(ctx, |state| {
                let handle = state.active.get(&thread).and_then(|stack| stack.last()).map_or(0, |active| active.handle);
                if let Some((_, held)) = state.made.get_mut(&handle) {
                    *held += 1;
                }
                handle
            });
            if whole(0) != 0 {
                let _ = memory.write_ptr_at(whole(0), u64::from(handle));
            }
            1
        }
        "AddRefActCtx" => {
            with(ctx, |state| state.made.get_mut(&args[0]).map(|(_, held)| *held += 1));
            1
        }
        // (One still active stays so: a thread holds it itself.)
        _ => {
            with(ctx, |state| {
                if let Some((_, held)) = state.made.get_mut(&args[0]) {
                    *held -= 1;
                    if *held == 0 {
                        state.made.remove(&args[0]);
                    }
                }
            });
            0
        }
    }
}

/// The replay's files, for `vm`'s tests too.
#[cfg(any(test, feature = "testing"))]
#[path = "sxs_testing.rs"]
pub mod testing;

#[cfg(all(test, feature = "std"))]
#[path = "sxs_tests.rs"]
mod tests;
