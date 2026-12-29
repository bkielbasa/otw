//! MSI.DLL: Windows Installer's API over OTW's engine (`engine`).
//!
//! - Records (`MsiCreateRecord`, `MsiRecord*`, `MsiFormatRecord`).
//! - The user interface: `MsiSetInternalUI` (OTW shows none of a
//!   package's dialogs), `MsiSetExternalUI` / `MsiSetExternalUIRecord`
//!   (the program's handler gets the action, progress and error messages),
//!   `MsiEnableLog`.
//! - Installing and removing: `MsiInstallProduct` (the package cached in
//!   `C:\WINDOWS\Installer`), `MsiConfigureProduct(Ex)` (removal, by the
//!   cached package). These are jobs (`jobs`): the handler and DLL custom
//!   actions are called from the program's own thread.
//! - What is installed: `MsiQueryProductState`, `MsiGetProductInfo(Ex)`,
//!   `MsiEnumProducts(Ex)`, `MsiEnumRelatedProducts`,
//!   `MsiGetComponentPath`, `MsiLocateComponent`, `MsiQueryFeatureState`.
//! - For DLL custom actions, on the session's handle: `MsiGetProperty`,
//!   `MsiSetProperty`, `MsiGetMode`, `MsiGetTargetPath`, `MsiProcessMessage`,
//!   `MsiEvaluateCondition`, `MsiGetLanguage`, the feature and component
//!   states (`MsiGetFeatureState`, `MsiSetFeatureState`,
//!   `MsiGetComponentState`, `MsiSetComponentState`) and the package's
//!   tables through `MsiGetActiveDatabase` and views
//!   (`MsiDatabaseOpenView`, `MsiViewExecute`, `MsiViewFetch`,
//!   `MsiViewClose`, `MsiViewGetColumnInfo`; `sql`), #667. In a custom
//!   action server each goes to the installing process (`server`).
//!
//! The functions taking strings are the W ones (and a few A ones).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{cell::RefCell, collections::HashMap, collections::VecDeque, rc::Rc};

use super::{
    db::Database,
    engine::{self, Message, Session, Step, System},
    products,
    server::{Reply, Request},
};
use crate::{
    kernel::pe::ImportName,
    win32::{jobs, jobs::Action, unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

const ERROR_SUCCESS: u32 = 0;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_MORE_DATA: u32 = 234;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_UNKNOWN_PRODUCT: u32 = 1605;
const ERROR_UNKNOWN_FEATURE: u32 = 1606;
const ERROR_UNKNOWN_COMPONENT: u32 = 1607;
const ERROR_UNKNOWN_PROPERTY: u32 = 1608;
const ERROR_FUNCTION_FAILED: u32 = 1627;
const ERROR_INSTALL_PACKAGE_OPEN_FAILED: u32 = 1619;
const ERROR_UNKNOWN_PATCH: u32 = 1647;

const INSTALLSTATE_UNKNOWN: u32 = u32::MAX;
const INSTALLSTATE_ABSENT: u32 = 2;
const INSTALLSTATE_LOCAL: u32 = 3;
const INSTALLSTATE_DEFAULT: u32 = 5;

/// INSTALLMESSAGE types.
pub const MESSAGE_ERROR: u32 = 0x0100_0000;
pub const MESSAGE_USER: u32 = 0x0300_0000;
pub const MESSAGE_INFO: u32 = 0x0400_0000;
pub const MESSAGE_ACTIONSTART: u32 = 0x0800_0000;
pub const MESSAGE_ACTIONDATA: u32 = 0x0900_0000;
pub const MESSAGE_PROGRESS: u32 = 0x0A00_0000;
pub const MESSAGE_INITIALIZE: u32 = 0x0C00_0000;
pub const MESSAGE_TERMINATE: u32 = 0x0D00_0000;
const IDCANCEL: u32 = 2;

/// MSI.DLL's exports by ordinal (programs link to it by ordinal).
pub fn ordinal_name(dll: &str, ordinal: u16) -> Option<&'static str> {
    if !dll.eq_ignore_ascii_case("msi.dll") {
        return None;
    }
    Some(match ordinal {
        7 => "MsiCloseAllHandles",
        8 => "MsiCloseHandle",
        31 => "MsiDatabaseOpenViewA",
        32 => "MsiDatabaseOpenViewW",
        16 => "MsiConfigureProductW",
        17 => "MsiCreateRecord",
        34 => "MsiDoActionW",
        44 => "MsiEnumProductsA",
        45 => "MsiEnumProductsW",
        47 => "MsiEvaluateConditionW",
        49 => "MsiGetActiveDatabase",
        50 => "MsiGetComponentStateA",
        51 => "MsiGetComponentStateW",
        57 => "MsiGetFeatureStateA",
        58 => "MsiGetFeatureStateW",
        63 => "MsiGetLanguage",
        64 => "MsiGetMode",
        66 => "MsiGetProductCodeW",
        67 => "MsiGetProductInfoA",
        70 => "MsiGetProductInfoW",
        73 => "MsiGetPropertyA",
        74 => "MsiGetPropertyW",
        76 => "MsiGetSourcePathW",
        80 => "MsiGetTargetPathW",
        87 => "MsiInstallProductA",
        88 => "MsiInstallProductW",
        90 => "MsiLocateComponentW",
        103 => "MsiProcessMessage",
        111 => "MsiQueryFeatureStateW",
        112 => "MsiQueryProductStateA",
        113 => "MsiQueryProductStateW",
        114 => "MsiRecordDataSize",
        115 => "MsiRecordGetFieldCount",
        116 => "MsiRecordGetInteger",
        117 => "MsiRecordGetStringA",
        118 => "MsiRecordGetStringW",
        119 => "MsiRecordIsNull",
        121 => "MsiRecordSetInteger",
        124 => "MsiRecordSetStringA",
        125 => "MsiRecordSetStringW",
        134 => "MsiSetComponentStateA",
        135 => "MsiSetComponentStateW",
        136 => "MsiSetExternalUIA",
        137 => "MsiSetExternalUIW",
        138 => "MsiSetFeatureStateA",
        139 => "MsiSetFeatureStateW",
        141 => "MsiSetInternalUI",
        143 => "MsiSetMode",
        144 => "MsiSetPropertyA",
        145 => "MsiSetPropertyW",
        158 => "MsiViewClose",
        159 => "MsiViewExecute",
        160 => "MsiViewFetch",
        166 => "MsiViewGetColumnInfo",
        167 => "MsiRecordClearData",
        168 => "MsiEnableLogA",
        169 => "MsiEnableLogW",
        170 => "MsiFormatRecordA",
        171 => "MsiFormatRecordW",
        173 => "MsiGetComponentPathW",
        190 => "MsiConfigureProductExW",
        204 => "MsiEnumRelatedProductsA",
        205 => "MsiEnumRelatedProductsW",
        238 => "MsiRemovePatchesW",
        244 => "MsiGetPatchInfoExW",
        246 => "MsiEnumProductsExW",
        248 => "MsiGetProductInfoExW",
        254 => "MsiDeterminePatchSequenceW",
        256 => "MsiSourceListAddSourceExW",
        278 => "MsiDetermineApplicablePatchesW",
        281 => "MsiSetExternalUIRecord",
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "MsiCloseAllHandles" => 0,
        "MsiCloseHandle" | "MsiGetLanguage" | "MsiGetActiveDatabase" | "MsiViewClose" | "MsiCreateRecord" | "MsiRecordGetFieldCount" | "MsiRecordClearData" | "MsiQueryProductStateW"
        | "MsiQueryProductStateA" => 1,
        "MsiRecordGetInteger" | "MsiRecordIsNull" | "MsiSetInternalUI" | "MsiEnumProductsW" | "MsiEnumProductsA"
        | "MsiGetMode" | "MsiInstallProductW" | "MsiInstallProductA" | "MsiQueryFeatureStateW" | "MsiEvaluateConditionW"
        | "MsiDoActionW" | "MsiGetProductCodeW" | "MsiViewExecute" | "MsiViewFetch" | "MsiRecordDataSize" => 2,
        "MsiRecordSetInteger" | "MsiRecordSetStringW" | "MsiRecordSetStringA" | "MsiSetExternalUIW" | "MsiSetExternalUIA"
        | "MsiEnableLogW" | "MsiEnableLogA" | "MsiLocateComponentW" | "MsiSetPropertyW" | "MsiSetPropertyA"
        | "MsiConfigureProductW" | "MsiProcessMessage" | "MsiSetMode" | "MsiDatabaseOpenViewA" | "MsiDatabaseOpenViewW"
        | "MsiViewGetColumnInfo" | "MsiSetFeatureStateA" | "MsiSetFeatureStateW" | "MsiSetComponentStateA"
        | "MsiSetComponentStateW" => 3,
        "MsiRecordGetStringW" | "MsiRecordGetStringA" | "MsiFormatRecordW" | "MsiFormatRecordA" | "MsiSetExternalUIRecord"
        | "MsiGetProductInfoW" | "MsiGetProductInfoA" | "MsiEnumRelatedProductsW" | "MsiEnumRelatedProductsA"
        | "MsiGetComponentPathW" | "MsiRemovePatchesW" | "MsiConfigureProductExW" | "MsiGetPropertyW" | "MsiGetPropertyA"
        | "MsiGetTargetPathW" | "MsiGetSourcePathW" | "MsiGetFeatureStateA" | "MsiGetFeatureStateW"
        | "MsiGetComponentStateA" | "MsiGetComponentStateW" => 4,
        "MsiDeterminePatchSequenceW" => 5,
        // MsiDetermineApplicablePatchesW(szProductPackagePath, cPatchInfo, pPatchInfo)
        "MsiDetermineApplicablePatchesW" => 3,
        "MsiGetProductInfoExW" => 6,
        // MsiGetPatchInfoExW(patch, product, sid, context, property, buffer, &length)
        "MsiGetPatchInfoExW" => 7,
        "MsiSourceListAddSourceExW" => 6,
        "MsiEnumProductsExW" => 8,
        _ => return None,
    })
}

/// A record's field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Null,
    Int(i32),
    Str(String),
}

#[derive(Debug)]
enum Handle {
    Record(Vec<Field>),
    /// A running install (for DLL custom actions).
    Session(Rc<RefCell<Session>>),
    /// A running install in another process, for a DLL custom action in
    /// the custom action server (`server`, #660): by its channel.
    Remote(u64),
    /// `MsiGetActiveDatabase`: a session's database (#667).
    Database(Target),
    /// `MsiDatabaseOpenView`: a query on a session's database; its rows
    /// once executed, the next to fetch first.
    View(View),
}

/// The install session a handle reaches: in this process, or in the
/// installing process for a custom action server's (#660).
#[derive(Clone, Debug)]
enum Target {
    Local(Rc<RefCell<Session>>),
    Remote(u64),
}

#[derive(Debug)]
struct View {
    target: Target,
    query: String,
    /// What `MsiViewExecute` found: None before it (or after
    /// `MsiViewClose`).
    rows: Option<VecDeque<Vec<Field>>>,
    columns: Vec<super::sql::ColumnInfo>,
}

/// The program's external user interface handler.
#[derive(Clone, Copy, Debug, Default)]
struct External {
    handler: u32,
    filter: u32,
    /// The program's pvContext, whole: pointer-sized, a 64-bit program's
    /// often a pointer to its own object above 4 GiB (#2100).
    context: u64,
    /// MsiSetExternalUIRecord's (a record handle, not text).
    record: bool,
}

#[derive(Debug, Default)]
pub struct MsiState {
    handles: HashMap<u32, Handle>,
    next: u32,
    ui_level: Option<u32>,
    external: Option<External>,
    /// MsiEnableLog: where an install's log goes.
    log: Option<String>,
    /// The last install's last error message, for msiexec's box.
    error: Option<String>,
}

/// The error message the last install ended with ("Out of disk space --
/// Volume: 'C:'; ..."), once.
pub fn take_error(ctx: &ApiContext) -> Option<String> {
    ctx.shared.borrow_mut().ext.get_mut::<MsiState>().error.take()
}

fn new_handle(ctx: &ApiContext, handle: Handle) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<MsiState>().next += 1;
    let id = 0x4D00_0000 + shared.ext.get_mut::<MsiState>().next;
    shared.ext.get_mut::<MsiState>().handles.insert(id, handle);
    id
}

/// A string at the program's whole address (a 64-bit program's may be
/// above 4 GiB, #2028); empty at NULL.
fn read_text(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr_at(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, va)).into_owned()
    }
}

/// Write a string to (buffer, &length in characters) as MSI does: the
/// length without the terminator; ERROR_MORE_DATA (and the length needed)
/// when it does not fit. Both at the program's whole addresses.
fn give_text(memory: &mut dyn GuestMemory, text: &str, buffer: u64, length: u64, wide: bool) -> u32 {
    let units: Vec<u16> = if wide { text.encode_utf16().collect() } else { text.bytes().map(u16::from).collect() };
    if length == 0 {
        return if buffer == 0 { ERROR_SUCCESS } else { ERROR_INVALID_PARAMETER };
    }
    let room = memory.read_u32_at(length).unwrap_or(0) as usize;
    let _ = memory.write_u32_at(length, units.len() as u32);
    if buffer == 0 {
        return ERROR_SUCCESS;
    }
    if room <= units.len() {
        if room > 0 {
            let cut = &units[..room - 1];
            if wide {
                unicode::write_wide_at(memory, buffer, cut, true);
            } else {
                let mut bytes: Vec<u8> = cut.iter().map(|&u| u as u8).collect();
                bytes.push(0);
                let _ = memory.write_bytes_at(buffer, &bytes);
            }
        }
        return ERROR_MORE_DATA;
    }
    if wide {
        unicode::write_wide_at(memory, buffer, &units, true);
    } else {
        let mut bytes = unicode::wide_to_ansi(&units);
        bytes.push(0);
        let _ = memory.write_bytes_at(buffer, &bytes);
    }
    ERROR_SUCCESS
}

/// The package's properties on a command line: `NAME=value NAME="a b"`.
pub fn parse_properties(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let start = i;
        while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
            i += 1;
        }
        let name: String = chars[start..i].iter().collect();
        if i >= chars.len() || chars[i] != '=' {
            continue;
        }
        i += 1;
        let mut value = String::new();
        let mut quoted = false;
        while i < chars.len() && (quoted || !chars[i].is_whitespace()) {
            if chars[i] == '"' {
                // "" inside quotes is a quote.
                if quoted && chars.get(i + 1) == Some(&'"') {
                    value.push('"');
                    i += 2;
                    continue;
                }
                quoted = !quoted;
            } else {
                value.push(chars[i]);
            }
            i += 1;
        }
        if !name.is_empty() {
            out.push((name, value));
        }
    }
    out
}

// ── The drive and registry, as the process may change them ──

/// OTW's drive and registry, as the process sees them.
pub struct OtwSystem<'a> {
    pub ctx: &'a ApiContext,
}

impl OtwSystem<'_> {
    fn host(&self, path: &str, op: crate::win32::security::FileOp) -> Option<std::path::PathBuf> {
        // Windows Installer is a 64-bit service: no file system redirector.
        crate::win32::crt::resolve_unredirected(self.ctx, path.as_bytes(), op).ok()
    }
}

fn to_registry(kind: u32, data: &[u8]) -> Vec<u8> {
    match kind {
        // (The registry keeps strings whole, in UTF-8, as the engine does, #728.)
        engine::REG_SZ | engine::REG_EXPAND_SZ | engine::REG_MULTI_SZ => String::from_utf8_lossy(data).into_owned().into_bytes(),
        _ => data.to_vec(),
    }
}

fn from_registry(kind: u32, data: Vec<u8>) -> Vec<u8> {
    match kind {
        engine::REG_SZ | engine::REG_EXPAND_SZ | engine::REG_MULTI_SZ => {
            String::from_utf8_lossy(&data).into_owned().into_bytes()
        }
        _ => data,
    }
}

impl System for OtwSystem<'_> {
    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.host(path, crate::win32::security::FileOp::Read)?).ok()
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), u32> {
        let host = self.host(path, crate::win32::security::FileOp::Write).ok_or(5u32)?;
        if let Some(parent) = host.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // A file it installed read-only is replaced all the same, as
        // Windows Installer clears its read-only first (#773).
        crate::win32::fileattr::make_writable(&host);
        std::fs::write(&host, data).map_err(|_| 5u32)
    }
    fn delete(&mut self, path: &str) -> bool {
        self.host(path, crate::win32::security::FileOp::Write).is_some_and(|h| {
            crate::win32::fileattr::make_writable(&h);
            std::fs::remove_file(h).is_ok()
        })
    }
    fn set_attributes(&mut self, path: &str, attributes: u32) {
        if let Some(host) = self.host(path, crate::win32::security::FileOp::Write) {
            let _ = crate::win32::fileattr::set(&host, attributes);
        }
    }
    fn create_dir(&mut self, path: &str) -> Result<(), u32> {
        let host = self.host(path, crate::win32::security::FileOp::CreateFolder).ok_or(5u32)?;
        std::fs::create_dir_all(host).map_err(|_| 5u32)
    }
    fn remove_dir(&mut self, path: &str) -> bool {
        self.host(path, crate::win32::security::FileOp::Write).is_some_and(|h| std::fs::remove_dir(h).is_ok())
    }
    fn exists(&mut self, path: &str) -> bool {
        self.host(path, crate::win32::security::FileOp::Read).is_some_and(|h| h.exists())
    }
    fn list(&mut self, dir: &str, pattern: &str) -> Vec<String> {
        let Some(host) = self.host(dir, crate::win32::security::FileOp::Read) else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(host) else { return Vec::new() };
        entries
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| engine::wildcard(pattern, name))
            .collect()
    }
    fn list_dirs(&mut self, dir: &str) -> Vec<String> {
        let Some(host) = self.host(dir, crate::win32::security::FileOp::Read) else { return Vec::new() };
        let Ok(entries) = std::fs::read_dir(host) else { return Vec::new() };
        entries.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    }
    fn control_service(&mut self, name: &str, control: &engine::ServiceControl) -> Result<(), u32> {
        use crate::win32::services;
        match control {
            engine::ServiceControl::Start(args) => services::api::start_without_waiting(self.ctx, name, args),
            engine::ServiceControl::Stop => services::send_control(name, services::SERVICE_CONTROL_STOP).map(|_| ()),
            engine::ServiceControl::Delete => {
                // A running service is stopped first.
                let _ = services::send_control(name, services::SERVICE_CONTROL_STOP);
                services::delete(name)
            }
        }
    }
    fn reg_get(&mut self, key: &str, name: &str) -> Option<(u32, Vec<u8>)> {
        let (kind, data) = crate::win32::registry::query(key, name)?;
        Some((kind, from_registry(kind, data)))
    }
    fn reg_set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]) {
        crate::win32::registry::set(key, name, kind, &to_registry(kind, data));
    }
    fn reg_create(&mut self, key: &str) {
        crate::win32::registry::create_key(key);
    }
    fn reg_delete_value(&mut self, key: &str, name: &str) {
        crate::win32::registry::delete_value(key, name);
    }
    fn reg_delete_tree(&mut self, key: &str) {
        crate::win32::registry::delete_key(key);
    }
    fn reg_subkeys(&mut self, key: &str) -> Vec<String> {
        crate::win32::registry::subkeys(key)
    }
    fn reg_value_names(&mut self, key: &str) -> Vec<String> {
        crate::win32::registry::values(key).into_iter().map(|(name, _, _)| name).collect()
    }
    fn env(&mut self, name: &str) -> Option<String> {
        crate::win32::env::get(self.ctx, name)
    }
    fn set_env(&mut self, name: &str, value: Option<&str>) {
        crate::win32::env::set(self.ctx, name, value);
    }
    fn shortcut(&mut self, path: &str, link: &engine::Link) -> Result<(), u32> {
        let bytes = crate::win32::lnk::write(&crate::win32::lnk::ShellLink {
            target: link.target.clone(),
            arguments: link.arguments.clone(),
            working_dir: link.directory.clone(),
            description: link.description.clone(),
            icon_location: link.icon.clone(),
            icon_index: link.icon_index,
            // (SW_SHOWNORMAL is the header's 0.)
            show_command: if link.show == crate::win32::lnk::SW_SHOWNORMAL { 0 } else { link.show },
            properties: Vec::new(),
        });
        self.write(path, &bytes)
    }
    fn free_space(&mut self, path: &str) -> Option<(u64, u32)> {
        let letter = path.bytes().next().filter(u8::is_ascii_alphabetic)?.to_ascii_uppercase();
        crate::win32::crt::drive_space(letter).map(|(free, _, cluster)| (free, cluster))
    }
    fn now(&mut self) -> [u16; 6] {
        let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let days = (seconds / 86_400) as i64;
        let rest = seconds % 86_400;
        // Days to a civil date (Howard Hinnant's algorithm).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        [year as u16, month as u16, day as u16, (rest / 3600) as u16, (rest / 60 % 60) as u16, (rest % 60) as u16]
    }
}

/// The system's properties for a session in this process.
pub fn system_properties(ctx: &ApiContext) -> Vec<(String, String)> {
    let token = ctx.shared.borrow().token.clone();
    let env = |name: &str| crate::win32::env::get(ctx, name);
    let folder = |key: &str, name: &str, fallback: &str| -> String {
        let value = crate::win32::registry::query(&format!("{key}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Folders"), name)
            .map(|(_, d)| String::from_utf8_lossy(&d).into_owned())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| fallback.into());
        if value.ends_with('\\') { value } else { format!("{value}\\") }
    };
    // The 64-bit view's program files folder, and the 32-bit one's (the
    // (x86) folder, as 64-bit Windows' installer has it, #483).
    let program_files_of = |key: &str, fallback: &str| {
        let folder = crate::win32::registry::query(key, "ProgramFilesDir")
            .map(|(_, d)| String::from_utf8_lossy(&d).into_owned())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| fallback.into());
        if folder.ends_with('\\') { folder } else { format!("{folder}\\") }
    };
    let current = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion";
    let program_files = program_files_of(current, crate::win32::PROGRAM_FILES);
    let program_files_x86 = program_files_of(&crate::win32::registry::wow64_key(current), crate::win32::PROGRAM_FILES_X86);
    let temp = env("TEMP").map(|t| if t.ends_with('\\') { t } else { format!("{t}\\") }).unwrap_or_else(|| "C:\\WINDOWS\\TEMP\\".into());
    let profile = token.user.profile.clone().unwrap_or_else(|| "C:\\WINDOWS".into());
    let hkcu = "HKEY_CURRENT_USER";
    let hklm = "HKEY_LOCAL_MACHINE";
    let (time, date) = {
        let now = OtwSystem { ctx }.now();
        (format!("{:02}:{:02}:{:02}", now[3], now[4], now[5]), format!("{:02}/{:02}/{:04}", now[1], now[2], now[0]))
    };
    let mut props: Vec<(String, String)> = [
        ("VersionNT", "603".to_string()),
        ("VersionNT64", "603".into()),
        ("WindowsBuild", "9600".into()),
        ("ServicePackLevel", "0".into()),
        ("VersionMsi", "5.00".into()),
        ("WindowsFolder", "C:\\WINDOWS\\".into()),
        ("WindowsVolume", "C:\\".into()),
        ("ROOTDRIVE", "C:\\".into()),
        // As on 64-bit Windows: 32-bit system files in SysWOW64, 64-bit
        // ones in the system folder (OTW's System32), #37.
        ("SystemFolder", "C:\\WINDOWS\\SysWOW64\\".into()),
        ("System64Folder", "C:\\WINDOWS\\SYSTEM\\".into()),
        ("System16Folder", "C:\\WINDOWS\\SYSTEM\\".into()),
        ("FontsFolder", "C:\\WINDOWS\\FONTS\\".into()),
        ("ProgramFilesFolder", program_files_x86.clone()),
        ("ProgramFiles64Folder", program_files.clone()),
        ("CommonFilesFolder", format!("{program_files_x86}Common Files\\")),
        ("CommonFiles64Folder", format!("{program_files}Common Files\\")),
        ("TempFolder", temp),
        ("CommonAppDataFolder", "C:\\ProgramData\\".into()),
        ("AppDataFolder", folder(hkcu, "AppData", &format!("{profile}\\AppData\\Roaming"))),
        ("LocalAppDataFolder", folder(hkcu, "Local AppData", &format!("{profile}\\AppData\\Local"))),
        ("PersonalFolder", folder(hkcu, "Personal", &format!("{profile}\\Documents"))),
        ("DesktopFolder", folder(hklm, "Common Desktop", &folder(hkcu, "Desktop", "C:\\WINDOWS\\Desktop"))),
        ("ProgramMenuFolder", folder(hklm, "Common Programs", &folder(hkcu, "Programs", "C:\\WINDOWS\\Start Menu\\Programs"))),
        ("StartMenuFolder", folder(hklm, "Common Start Menu", &folder(hkcu, "Start Menu", "C:\\WINDOWS\\Start Menu"))),
        ("StartupFolder", folder(hklm, "Common Startup", &folder(hkcu, "Startup", "C:\\WINDOWS\\Start Menu\\Programs\\StartUp"))),
        ("LogonUser", token.user.name.clone()),
        ("UserSID", token.user.sid.to_string()),
        ("ComputerName", crate::win32::security::token::COMPUTER.into()),
        ("ProcessorArchitecture", "AMD64".into()),
        ("Intel", "6".into()),
        ("Time", time),
        ("Date", date),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b))
    .collect();
    if token.user.admin {
        props.push(("AdminUser".into(), "1".into()));
    }
    if token.elevated || !token.user.admin && token.user.profile.is_none() {
        props.push(("Privileged".into(), "1".into()));
    }
    props
}

// ── Installs as jobs ──

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waiting {
    /// Nothing: the next step.
    Nothing,
    /// The handler, about a message (and the record handed to it).
    Message(u32, u32),
    /// A DLL or program custom action.
    Custom,
}

/// An install or removal in progress.
pub struct Job {
    session: Rc<RefCell<Session>>,
    /// The session's handle (custom actions get it).
    handle: u32,
    external: Option<External>,
    queue: VecDeque<(u32, Message)>,
    waiting: Waiting,
    /// The custom action running: its name and whether its result is
    /// ignored.
    custom: Option<(String, bool)>,
    /// Files written for the install (custom action DLLs).
    temporary: Vec<String>,
    log: Option<String>,
    /// The session's result, once it is over (messages may still be on
    /// their way).
    finished: Option<u32>,
    /// A custom action's call, after the messages before it.
    deferred: Option<Action>,
    /// The program a custom action started, waited for.
    program: Option<u32>,
    /// The DLL a custom action called, let go once it returned (#2451).
    module: Option<u32>,
    /// msiexec's progress window, if it shows one.
    ui: Option<Shown>,
    /// msiexec's own install, in a process of its own: the desktop may
    /// look at it now and then while the install runs in its one call
    /// (#482), and when it last did.
    own: bool,
    breathed: Option<std::time::Instant>,
    /// The session's last error message.
    error: Option<String>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "msi::Job({})", self.session.borrow().product_code())
    }
}

/// The type and text a message goes to the handler as.
fn message_parts(message: &Message, now: [u16; 6]) -> (u32, String, Vec<Field>) {
    match message {
        Message::ActionStart(name, description) => {
            let text = format!("Action {:02}:{:02}:{:02}: {name}. {description}", now[3], now[4], now[5]);
            (MESSAGE_ACTIONSTART, text.clone(), vec![Field::Str(text), Field::Str(name.clone()), Field::Str(description.clone()), Field::Null])
        }
        Message::ActionData(text) => (MESSAGE_ACTIONDATA, text.clone(), vec![Field::Str(text.clone()), Field::Str(text.clone())]),
        Message::Progress(values) => {
            let text = values.iter().enumerate().map(|(i, v)| format!("{}: {v} ", i + 1)).collect::<String>();
            let mut fields = vec![Field::Null];
            fields.extend(values.iter().map(|&v| Field::Int(v)));
            (MESSAGE_PROGRESS, text, fields)
        }
        Message::Info(text) => (MESSAGE_INFO, text.clone(), vec![Field::Str(text.clone())]),
        // MB_OK | MB_ICONERROR.
        Message::Error(text) => (MESSAGE_ERROR | 0x10, text.clone(), vec![Field::Str(text.clone())]),
    }
}

impl Job {
    fn new(ctx: &ApiContext, session: Session) -> Self {
        let session = Rc::new(RefCell::new(session));
        let handle = new_handle(ctx, Handle::Session(session.clone()));
        let (external, log) = {
            let shared = ctx.shared.borrow();
            (shared.ext.get::<MsiState>().external, shared.ext.get::<MsiState>().log.clone())
        };
        Job {
            session,
            handle,
            external,
            queue: VecDeque::new(),
            waiting: Waiting::Nothing,
            custom: None,
            temporary: Vec::new(),
            log,
            finished: None,
            deferred: None,
            program: None,
            module: None,
            ui: None,
            own: false,
            breathed: None,
            error: None,
        }
    }

    /// Queue the session's messages for the handler.
    fn collect(&mut self) {
        let messages: Vec<Message> = std::mem::take(&mut self.session.borrow_mut().messages);
        if let Some(text) = messages.iter().rev().find_map(|m| if let Message::Error(text) = m { Some(text) } else { None }) {
            self.error = Some(text.clone());
        }
        let Some(external) = self.external else { return };
        for message in messages {
            let kind = message_parts(&message, [0; 6]).0;
            if external.filter & (1 << (kind >> 24)) != 0 {
                self.queue.push_back((kind, message));
            }
        }
    }

    pub fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) -> Action {
        let mut sys = OtwSystem { ctx };
        match std::mem::replace(&mut self.waiting, Waiting::Nothing) {
            Waiting::Message(kind, record) => {
                if record != 0 {
                    ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.remove(&record);
                }
                // Cancel, from the progress the user saw.
                if result == IDCANCEL && self.finished.is_none() && matches!(kind, MESSAGE_PROGRESS | MESSAGE_ACTIONSTART | MESSAGE_ACTIONDATA) {
                    let step = self.session.borrow_mut().fail(&mut sys, "user", engine::ERROR_INSTALL_USEREXIT);
                    self.after(step);
                }
            }
            Waiting::Custom => {
                // Its DLL's file may be replaced and deleted again.
                if let Some(module) = self.module.take() {
                    crate::win32::modrefs::release(ctx, memory, module);
                }
                // A program's action: its exit code, not the wait's.
                let result = match self.program.take() {
                    Some(pid) => crate::win32::kobj::exit_code(pid).unwrap_or(0),
                    None => result,
                };
                if let Some((action, ignore)) = self.custom.take() {
                    let step = self.session.borrow_mut().custom_done(&mut sys, &action, result, ignore);
                    self.after(step);
                }
            }
            Waiting::Nothing => {}
        }
        loop {
            if let Some((kind, message)) = self.queue.pop_front() {
                let external = self.external.expect("queued for a handler");
                let now = sys.now();
                let (_, text, fields) = message_parts(&message, now);
                let argument = if external.record {
                    new_handle(ctx, Handle::Record(fields))
                } else {
                    let units: Vec<u16> = text.encode_utf16().collect();
                    let block = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2).unwrap_or(0);
                    unicode::write_wide(memory, block, &units, true);
                    self.temporary.push(format!("#{block}"));
                    block
                };
                self.waiting = Waiting::Message(kind, if external.record { argument } else { 0 });
                // (The context as the program gave it, all 64 bits.)
                return Action::CallWide(external.handler, vec![external.context, u64::from(kind), u64::from(argument)]);
            }
            if let Some(code) = self.finished {
                if let Some(ui) = self.ui.take() {
                    ui.window.close(ctx, memory);
                }
                return self.done(ctx, code);
            }
            let step = if self.own {
                let mut shown = Showing { sys: OtwSystem { ctx }, memory: &mut *memory, ui: self.ui.as_mut(), breathed: &mut self.breathed };
                self.session.borrow_mut().step(&mut shown)
            } else {
                self.session.borrow_mut().step(&mut sys)
            };
            if let Step::Custom { action, kind, source, target } = &step {
                let ignore = kind & 0x40 != 0;
                match self.custom_call(ctx, memory, action, *kind, source, target) {
                    Ok(call) => {
                        self.collect();
                        self.custom = Some((action.clone(), ignore));
                        // The handler hears of the action first; the call
                        // is made after.
                        if self.queue.is_empty() {
                            self.waiting = Waiting::Custom;
                            return call;
                        }
                        self.deferred = Some(call);
                    }
                    Err(code) => {
                        let step = self.session.borrow_mut().custom_done(&mut sys, action, code.unwrap_or(1603), ignore);
                        self.after(step);
                    }
                }
            } else {
                self.after(step);
            }
            if self.queue.is_empty() {
                if let Some(call) = self.deferred.take() {
                    self.waiting = Waiting::Custom;
                    return call;
                }
            }
        }
    }

    /// Note what the session's step came to.
    fn after(&mut self, step: Step) {
        self.collect();
        if let Step::Done(code) = step {
            self.finished = Some(code);
        }
    }

    /// The call that runs a DLL or program custom action; Err with the
    /// program's exit code when it ran already, Err(None) when it cannot.
    fn custom_call(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, action: &str, kind: u32, source: &str, target: &str) -> Result<Action, Option<u32>> {
        let mut sys = OtwSystem { ctx };
        match kind & 0x3F {
            // A DLL in the Binary table, or a file of the package: its
            // function, given the session.
            1 | 17 => {
                let path = if kind & 0x3F == 1 {
                    let data = self.session.borrow().db.raw_stream(&format!("Binary.{source}")).ok_or(None)?;
                    let path = format!("C:\\WINDOWS\\TEMP\\MSI{:X}.tmp", self.handle.wrapping_add(self.temporary.len() as u32));
                    sys.write(&path, &data).map_err(|_| None)?;
                    self.temporary.push(path.clone());
                    path
                } else {
                    source.to_string()
                };
                // A DLL not as wide as this process: in a custom action
                // server of its width (#660). A 32-bit DLL for Windows NT
                // in a process told Windows 95: in SysWOW64's, where it is
                // NT's (#689); in this process when no server can start.
                let (process64, windows95) = {
                    let shared = ctx.shared.borrow();
                    (shared.x64 || shared.arm64, !shared.needs_nt && shared.launcher.0.is_some())
                };
                if let Some(dll64) = super::server::server_width(ctx, &path, process64, windows95) {
                    return Err(Some(self.in_server(ctx, memory, action, &path, target, dll64)?));
                }
                let module = crate::win32::module::load_library(ctx, memory, &path, 0).map_err(|_| None)?;
                let Some(entry) = crate::win32::module::proc_address(ctx, memory, module, &ImportName::ByName(target.into()), 0) else {
                    crate::win32::modrefs::release(ctx, memory, module);
                    return Err(None);
                };
                self.module = Some(module);
                if std::env::var_os("OTW_TRACE_MSI").is_some() {
                    eprintln!("[msi] custom action {action}: {path}!{target}");
                }
                Ok(Action::Call(entry, vec![self.handle]))
            }
            // Programs: run to the end.
            2 | 18 | 34 | 50 => {
                let program = match kind & 0x3F {
                    2 => {
                        let data = self.session.borrow().db.raw_stream(&format!("Binary.{source}")).ok_or(None)?;
                        let path = format!("C:\\WINDOWS\\TEMP\\MSI{:X}.exe", self.handle.wrapping_add(self.temporary.len() as u32));
                        sys.write(&path, &data).map_err(|_| None)?;
                        self.temporary.push(path.clone());
                        path
                    }
                    34 => String::new(),
                    _ => source.to_string(),
                };
                let command = if program.is_empty() { target.to_string() } else { format!("\"{program}\" {target}") };
                let path = if program.is_empty() {
                    let line = command.trim_start();
                    match line.strip_prefix('"') {
                        Some(quoted) => quoted.split('"').next().unwrap_or("").to_string(),
                        None => line.split(' ').next().unwrap_or("").to_string(),
                    }
                } else {
                    program
                };
                let directory = if kind & 0x3F == 34 { source.to_string() } else { String::new() };
                let launcher = ctx.shared.borrow().launcher.0.clone().ok_or(None)?;
                let options = crate::win32::LaunchOptions { environment: Some(crate::win32::env::block(ctx)), ..Default::default() };
                let pid = launcher.start(ctx, path.as_bytes(), command.as_bytes(), directory.as_bytes(), options).map_err(|_| None)?;
                // It runs alongside: the program's thread waits for it.
                let process = crate::win32::sync::process_handle(ctx, pid);
                let wait = crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", "WaitForSingleObject").ok_or(None)?;
                self.program = Some(pid);
                Ok(Action::Call(wait, vec![process, u32::MAX]))
            }
            _ => Err(None),
        }
    }

    /// Run DLL custom action `action` (`dll`'s function `function`) in a
    /// custom action server as wide as the DLL (`dll64`), answering what
    /// it asks of the session until it ends: what the function returned,
    /// or `None` when the server could not start.
    fn in_server(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, action: &str, dll: &str, function: &str, dll64: bool) -> Result<u32, Option<u32>> {
        let launcher = ctx.shared.borrow().launcher.0.clone().ok_or(None)?;
        let id = super::server::open();
        let program = super::server::program(dll64);
        let line = super::server::command_line(program, id, dll, function);
        if std::env::var_os("OTW_TRACE_MSI").is_some() {
            eprintln!("[msi] custom action {action}: {dll}!{function} in a {}-bit custom action server", if dll64 { 64 } else { 32 });
        }
        let options = crate::win32::LaunchOptions { environment: Some(crate::win32::env::block(ctx)), ..Default::default() };
        let pid = match launcher.start(ctx, program.as_bytes(), line.as_bytes(), b"", options) {
            Ok(pid) => pid,
            Err(error) => {
                if std::env::var_os("OTW_TRACE_MSI").is_some() {
                    eprintln!("[msi] the custom action server did not start: {error}");
                }
                super::server::close(id);
                return Err(None);
            }
        };
        let session = self.session.clone();
        let code = super::server::serve(ctx, memory, id, || crate::win32::kobj::exit_code(pid), |request| perform(&mut session.borrow_mut(), request));
        if std::env::var_os("OTW_TRACE_MSI").is_some() {
            eprintln!("[msi] custom action {action} returned {code}");
        }
        Ok(code)
    }

    fn done(&mut self, ctx: &ApiContext, code: u32) -> Action {
        let session = self.session.borrow();
        if std::env::var_os("OTW_TRACE_MSI").is_some() {
            eprintln!("[msi] {} finished: {code}", session.product_code());
        }
        if let Some(path) = &self.log {
            let mut sys = OtwSystem { ctx };
            let mut text = sys.read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            for line in &session.log {
                text.push_str(line);
                text.push_str("\r\n");
            }
            text.push_str(&format!("=== {} returned {code} ===\r\n", session.prop("ProductName")));
            let _ = sys.write(path, text.as_bytes());
        }
        crate::win32::registry::flush();
        ctx.shared.borrow_mut().ext.get_mut::<MsiState>().error = if code == 0 { None } else { self.error.clone() };
        Action::Finish(code)
    }

    pub fn finish(self, ctx: &ApiContext) {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.get_mut::<MsiState>().handles.remove(&self.handle);
        for file in &self.temporary {
            if let Some(block) = file.strip_prefix('#').and_then(|b| b.parse().ok()) {
                shared.heap.free(block);
            }
        }
        drop(shared);
        let mut sys = OtwSystem { ctx };
        for file in self.temporary.iter().filter(|f| !f.starts_with('#')) {
            sys.delete(file);
        }
    }
}

/// msiexec's progress window over an install (#482): what is being
/// copied and how much of it, kept up to date while the install runs
/// inside msiexec's one call.
pub struct Shown {
    window: crate::win32::controls::ProgressWindow,
    /// The package's files' bytes, and those written so far.
    total: u64,
    done: u64,
    /// The file last written.
    name: String,
    /// When the window was last brought up to date.
    last: Option<std::time::Instant>,
    cancelled: bool,
}

impl Shown {
    fn open(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: &Session, doing: &str) -> Option<Self> {
        let total: u64 = session.db.records("File").iter().map(|r| r.int("FileSize").unwrap_or(0).max(0) as u64).sum();
        let text = format!("{doing} {}.", session.prop("ProductName"));
        let window = crate::win32::controls::ProgressWindow::open(ctx, memory, &session.prop("ProductName"), &text)?;
        Some(Shown { window, total, done: 0, name: String::new(), last: None, cancelled: false })
    }

    /// `written` more bytes of the file at `path` (none: still at the
    /// last one): shown at most ten times a second. Whether the user
    /// cancelled.
    fn wrote(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, path: Option<&str>, written: u64) -> bool {
        self.done += written;
        if let Some(path) = path {
            self.name = path.rsplit('\\').next().unwrap_or(path).to_string();
        }
        let now = std::time::Instant::now();
        if self.last.is_some_and(|last| now.duration_since(last) < std::time::Duration::from_millis(100)) {
            return self.cancelled;
        }
        self.last = Some(now);
        let permille = (self.done.saturating_mul(1000) / self.total.max(1)).min(1000) as u32;
        let detail = format!("Copying new files: {}", self.name);
        self.cancelled |= self.window.update(ctx, memory, &detail, permille);
        self.cancelled
    }
}

/// OTW's drive and registry for msiexec's own install: its progress
/// window kept up to date as files are written, and the desktop let in
/// now and then. The install runs inside one call, which holds msiexec's
/// lock, and the desktop takes each program's lock to look at its
/// windows: LibreOffice's install froze the whole screen, the User
/// Account Control screen still up, for the minutes it ran (#482).
struct Showing<'a, 'b> {
    sys: OtwSystem<'a>,
    memory: &'b mut dyn GuestMemory,
    ui: Option<&'b mut Shown>,
    breathed: &'b mut Option<std::time::Instant>,
}

/// How often msiexec's install lets the desktop in.
const BREATH: std::time::Duration = std::time::Duration::from_millis(30);

impl System for Showing<'_, '_> {
    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        self.sys.read(path)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), u32> {
        // Cancel: the install stops and is undone (ERROR_INSTALL_USEREXIT).
        if let Some(ui) = self.ui.as_deref_mut() {
            if ui.wrote(self.sys.ctx, &mut *self.memory, Some(path), data.len() as u64) {
                return Err(engine::ERROR_INSTALL_USEREXIT);
            }
        }
        let written = self.sys.write(path, data);
        self.breathe();
        written
    }
    fn breathe(&mut self) {
        let now = std::time::Instant::now();
        if self.breathed.is_some_and(|last| now.duration_since(last) < BREATH) {
            return;
        }
        *self.breathed = Some(now);
        if let Some(ui) = self.ui.as_deref_mut() {
            ui.wrote(self.sys.ctx, &mut *self.memory, None, 0);
        }
        // The lock given up for a moment: a desktop waiting for it takes
        // it first.
        crate::win32::slow::blocking(self.sys.ctx, || ());
    }
    fn delete(&mut self, path: &str) -> bool {
        self.sys.delete(path)
    }
    fn set_attributes(&mut self, path: &str, attributes: u32) {
        self.sys.set_attributes(path, attributes)
    }
    fn create_dir(&mut self, path: &str) -> Result<(), u32> {
        self.sys.create_dir(path)
    }
    fn remove_dir(&mut self, path: &str) -> bool {
        self.sys.remove_dir(path)
    }
    fn exists(&mut self, path: &str) -> bool {
        self.sys.exists(path)
    }
    fn list(&mut self, dir: &str, pattern: &str) -> Vec<String> {
        self.sys.list(dir, pattern)
    }
    fn list_dirs(&mut self, dir: &str) -> Vec<String> {
        self.sys.list_dirs(dir)
    }
    fn control_service(&mut self, name: &str, control: &engine::ServiceControl) -> Result<(), u32> {
        self.sys.control_service(name, control)
    }
    fn reg_get(&mut self, key: &str, name: &str) -> Option<(u32, Vec<u8>)> {
        self.sys.reg_get(key, name)
    }
    fn reg_set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]) {
        self.sys.reg_set(key, name, kind, data)
    }
    fn reg_create(&mut self, key: &str) {
        self.sys.reg_create(key)
    }
    fn reg_delete_value(&mut self, key: &str, name: &str) {
        self.sys.reg_delete_value(key, name)
    }
    fn reg_delete_tree(&mut self, key: &str) {
        self.sys.reg_delete_tree(key)
    }
    fn reg_subkeys(&mut self, key: &str) -> Vec<String> {
        self.sys.reg_subkeys(key)
    }
    fn reg_value_names(&mut self, key: &str) -> Vec<String> {
        self.sys.reg_value_names(key)
    }
    fn env(&mut self, name: &str) -> Option<String> {
        self.sys.env(name)
    }
    fn set_env(&mut self, name: &str, value: Option<&str>) {
        self.sys.set_env(name, value)
    }
    fn shortcut(&mut self, path: &str, link: &engine::Link) -> Result<(), u32> {
        self.sys.shortcut(path, link)
    }
    fn now(&mut self) -> [u16; 6] {
        self.sys.now()
    }
    fn free_space(&mut self, path: &str) -> Option<(u64, u32)> {
        self.sys.free_space(path)
    }
}

/// Open a package for a session: its database, read as the process may.
fn open_package(ctx: &ApiContext, path: &str) -> Result<Database, u32> {
    let mut sys = OtwSystem { ctx };
    let trace = std::env::var_os("OTW_TRACE_MSI").is_some();
    let Some(bytes) = sys.read(path) else {
        if trace {
            eprintln!("[msi] cannot read {path}");
        }
        return Err(ERROR_INSTALL_PACKAGE_OPEN_FAILED);
    };
    Database::open(bytes).map_err(|why| {
        if trace {
            eprintln!("[msi] {path} is not a package: {why}");
        }
        ERROR_INSTALL_PACKAGE_OPEN_FAILED
    })
}

/// Copy a package to `C:\WINDOWS\Installer` (where removal finds it):
/// without its embedded cabinets, as Windows Installer caches it (#482: a
/// copy of LibreOffice's whole 376 MB package filled the drive). A repair
/// finds its files at the source it was installed from.
fn cache_package(ctx: &ApiContext, db: &Database, path: &str, code: &str) -> Option<String> {
    let mut sys = OtwSystem { ctx };
    if let Some(existing) = products::info(&mut sys, code, "LocalPackage").filter(|p| sys.exists(p)) {
        return Some(existing);
    }
    let bytes = match db.without_streams(&db.embedded_cabinets()) {
        Some(bytes) => bytes,
        None => sys.read(path)?,
    };
    let digest = crate::win32::cryptapi::sha1(code.as_bytes());
    let name = format!("C:\\WINDOWS\\Installer\\{:02x}{:02x}{:02x}{:02x}.msi", digest[0], digest[1], digest[2], digest[3]);
    sys.write(&name, &bytes).ok()?;
    Some(name)
}

/// Start an install of `path` with `command` properties.
fn install(ctx: &ApiContext, path: &str, command: &str) -> Result<Job, u32> {
    let db = open_package(ctx, path)?;
    let mut properties = parse_properties(command);
    let code = db.records("Property").iter().find(|r| r.str("Property") == "ProductCode").map(|r| r.str("Value").to_string()).unwrap_or_default();
    let mut sys = OtwSystem { ctx };
    let removing = properties.iter().any(|(n, v)| n == "REMOVE" && v.eq_ignore_ascii_case("ALL"));
    if products::is_installed(&mut sys, &code) {
        properties.push(("Installed".into(), "1".into()));
        properties.push(("ProductState".into(), "5".into()));
    } else {
        properties.push(("ProductState".into(), "-1".into()));
    }
    if !removing {
        if let Some(cached) = cache_package(ctx, &db, path, &code) {
            properties.push(("OTW_LocalPackage".into(), cached));
        }
    }
    properties.push(("UILevel".into(), ctx.shared.borrow().ext.get::<MsiState>().ui_level.unwrap_or(5).to_string()));
    let mut session = Session::new(db, path, &system_properties(ctx), &properties);
    session.begin();
    Ok(Job::new(ctx, session))
}

/// Remove an installed product, or install it again (by its cached
/// package).
fn configure(ctx: &ApiContext, code: &str, state: u32, command: &str) -> Result<Job, u32> {
    let mut sys = OtwSystem { ctx };
    if !products::is_installed(&mut sys, code) {
        return Err(ERROR_UNKNOWN_PRODUCT);
    }
    let package = products::info(&mut sys, code, "LocalPackage").unwrap_or_default();
    let command = match state {
        INSTALLSTATE_ABSENT => format!("{command} REMOVE=ALL"),
        _ => format!("{command} REINSTALL=ALL"),
    };
    if package.is_empty() || !sys.exists(&package) {
        if state == INSTALLSTATE_ABSENT {
            products::unregister(&mut sys, code, true);
        }
        return Err(ERROR_INSTALL_PACKAGE_OPEN_FAILED);
    }
    install(ctx, &package, &command)
}

/// Install a package (or do what its properties ask) to the end, from
/// inside the call: msiexec's (`by_msiexec`: whether it shows its
/// progress window), or MsiInstallProductA's (None).
pub fn install_package(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, command: &str, by_msiexec: Option<bool>) -> u32 {
    match install(ctx, path, command) {
        Ok(mut job) => {
            job.own = by_msiexec.is_some();
            if by_msiexec == Some(true) {
                job.ui = Shown::open(ctx, memory, &job.session.borrow(), "Please wait while Windows Installer installs");
            }
            let first = job.step(ctx, memory, 0);
            jobs::run(ctx, memory, Box::new(job), first)
        }
        Err(code) => code,
    }
}

/// Remove an installed product (by its code, or its package's path).
pub fn remove_product(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: &str, command: &str, by_msiexec: Option<bool>) -> u32 {
    let started = if target.starts_with('{') {
        configure(ctx, target, INSTALLSTATE_ABSENT, command)
    } else {
        install(ctx, target, &format!("{command} REMOVE=ALL"))
    };
    match started {
        Ok(mut job) => {
            job.own = by_msiexec.is_some();
            if by_msiexec == Some(true) {
                job.ui = Shown::open(ctx, memory, &job.session.borrow(), "Please wait while Windows Installer removes");
            }
            let first = job.step(ctx, memory, 0);
            jobs::run(ctx, memory, Box::new(job), first)
        }
        Err(code) => code,
    }
}

impl jobs::Steps for Job {
    fn step(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, result: u32) -> Action {
        Job::step(self, ctx, memory, result)
    }

    fn finish(self: Box<Self>, ctx: &ApiContext) {
        Job::finish(*self, ctx);
    }
}

/// The custom action server's call (#660): the function takes the
/// session's handle and returns the action's result.
#[derive(Debug)]
struct ServerCall;

impl jobs::Steps for ServerCall {
    fn step(&mut self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, result: u32) -> Action {
        Action::Finish(result)
    }

    fn finish(self: Box<Self>, _ctx: &ApiContext) {}
}

/// msiexec as Windows Installer's custom action server (`server`, #660):
/// load the DLL, call its function with a handle to the session behind
/// channel `id` (in the process that installs) and return what it
/// returned; 1603 (ERROR_INSTALL_FAILURE) when it cannot.
pub fn run_server(ctx: &ApiContext, memory: &mut dyn GuestMemory, id: u64, dll: &str, function: &str) -> u32 {
    let handle = new_handle(ctx, Handle::Remote(id));
    let entry = crate::win32::module::load_library(ctx, memory, dll, 0)
        .ok()
        .and_then(|module| crate::win32::module::proc_address(ctx, memory, module, &ImportName::ByName(function.into()), 0));
    let Some(entry) = entry else {
        if std::env::var_os("OTW_TRACE_MSI").is_some() {
            eprintln!("[msi] custom action server: {dll}!{function} not found");
        }
        return 1603;
    };
    let code = jobs::run(ctx, memory, Box::new(ServerCall), Action::Call(entry, vec![handle]));
    ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.remove(&handle);
    code
}

/// A job function's job, started on its arguments.
pub fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, api: &str, args: &[u32]) -> (Option<jobs::Job>, Action) {
    // (The strings whole: a 64-bit program's call, made directly, may have
    // them above 4 GiB.)
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let started = match api {
        "MsiInstallProductW" => {
            let (path, command) = (read_text(memory, w(0), true), read_text(memory, w(1), true));
            install(ctx, &path, &command)
        }
        "MsiConfigureProductExW" => {
            let (code, command) = (read_text(memory, w(0), true), read_text(memory, w(3), true));
            configure(ctx, &code, args[2], &command)
        }
        "MsiConfigureProductW" => configure(ctx, &read_text(memory, w(0), true), args[2], ""),
        _ => Err(ERROR_INVALID_PARAMETER),
    };
    match started {
        Ok(mut job) => {
            let action = job.step(ctx, memory, 0);
            (Some(Box::new(job)), action)
        }
        Err(code) => {
            if std::env::var_os("OTW_TRACE_MSI").is_some() {
                eprintln!("[msi] {api} failed: {code}");
            }
            (None, Action::Finish(code))
        }
    }
}

fn record_field(ctx: &ApiContext, handle: u32, field: u32) -> Option<Field> {
    match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&handle) {
        Some(Handle::Record(fields)) => Some(fields.get(field as usize).cloned().unwrap_or(Field::Null)),
        _ => None,
    }
}

/// Ask the session behind `handle` (in this process, or the installing
/// one's for a custom action server's handle); `None` for a handle that is
/// no session.
fn on_session(ctx: &ApiContext, handle: u32, request: Request) -> Option<Reply> {
    ask(ctx, &session_target(ctx, handle)?, request)
}

/// The session a session handle is.
fn session_target(ctx: &ApiContext, handle: u32) -> Option<Target> {
    match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&handle) {
        Some(Handle::Session(session)) => Some(Target::Local(session.clone())),
        Some(Handle::Remote(id)) => Some(Target::Remote(*id)),
        _ => None,
    }
}

/// Ask `target`'s session.
fn ask(ctx: &ApiContext, target: &Target, request: Request) -> Option<Reply> {
    match target {
        Target::Local(session) => Some(perform(&mut session.borrow_mut(), request)),
        Target::Remote(id) => super::server::ask(ctx, *id, request),
    }
}

/// `MsiGetFeatureState` and `MsiGetComponentState`: the two states to
/// `installed` and `action` (either may be NULL).
fn give_states(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: u32, request: Request, installed: u64, action: u64, unknown: u32) -> u32 {
    match on_session(ctx, session, request) {
        Some(Reply::States(now, then)) => {
            for (at, value) in [(installed, now), (action, then)] {
                if at != 0 {
                    let _ = memory.write_u32_at(at, value as u32);
                }
            }
            ERROR_SUCCESS
        }
        Some(reply) => match reply.number() {
            ERROR_SUCCESS => unknown,
            code => code,
        },
        None => ERROR_INVALID_HANDLE,
    }
}

/// What a custom action asks of its session comes to (in the process
/// that installs).
pub fn perform(session: &mut Session, request: Request) -> Reply {
    match request {
        // A custom action from the script sees its context only (#673).
        Request::Property(name) => Reply::Text(session.action_prop(&name)),
        Request::SetProperty(name, value) => {
            session.set_prop(&name, &value);
            Reply::Number(ERROR_SUCCESS)
        }
        Request::Mode(mode) => Reply::Number(u32::from(session.mode(mode))),
        Request::TargetPath(folder) => Reply::Text(session.dirs.get(&folder).cloned().unwrap_or_else(|| session.prop(&folder))),
        Request::Condition(text) => {
            let lookup = |r: super::cond::Ref<'_>| match r {
                super::cond::Ref::Property(name) => session.prop(name),
                _ => String::new(),
            };
            Reply::Number(match super::cond::evaluate(&text, &lookup) {
                Some(true) => 1,
                Some(false) => 0,
                None => 3, // MSICONDITION_ERROR
            })
        }
        Request::Format(fields) => Reply::Text(format_fields(&fields, Some(session))),
        // To the log; errors return IDOK.
        Request::Message(kind, fields) => {
            let text = format_fields(&fields, Some(session));
            session.log.push(text);
            Reply::Number(u32::from(kind & 0xFF00_0000 == MESSAGE_ERROR))
        }
        // The session's database, as the package has it.
        Request::Check(query) => Reply::Number(super::sql::check(&session.db, &query).map_or_else(|code| code, |_| ERROR_SUCCESS)),
        Request::Query(query, parameters) => match super::sql::run(&session.db, &query, &parameters) {
            Ok(rows) => Reply::Rows(rows),
            Err(code) => Reply::Number(code),
        },
        Request::FeatureState(name) => match session.feature_states(&name) {
            Some((installed, action)) => Reply::States(installed, action),
            None => Reply::Number(ERROR_UNKNOWN_FEATURE),
        },
        Request::ComponentState(name) => match session.component_states(&name) {
            Some((installed, action)) => Reply::States(installed, action),
            None => Reply::Number(ERROR_UNKNOWN_COMPONENT),
        },
        Request::SetFeatureState(name, state) => match session.set_feature_state(&name, state) {
            Some(()) => Reply::Number(ERROR_SUCCESS),
            None if session.features.contains_key(&name) => Reply::Number(ERROR_INVALID_PARAMETER),
            None => Reply::Number(ERROR_UNKNOWN_FEATURE),
        },
        Request::SetComponentState(name, state) => match session.set_component_state(&name, state) {
            Some(()) => Reply::Number(ERROR_SUCCESS),
            None if session.components.contains_key(&name) => Reply::Number(ERROR_INVALID_PARAMETER),
            None => Reply::Number(ERROR_UNKNOWN_COMPONENT),
        },
    }
}

fn field_text(field: &Field) -> String {
    match field {
        Field::Null => String::new(),
        Field::Int(v) => v.to_string(),
        Field::Str(s) => s.clone(),
    }
}

fn record_fields(ctx: &ApiContext, record: u32) -> Option<Vec<Field>> {
    match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&record) {
        Some(Handle::Record(fields)) => Some(fields.clone()),
        _ => None,
    }
}

/// MsiFormatRecord: field 0 formatted with the record's fields (and the
/// session's properties, with a session).
fn format_record(ctx: &ApiContext, session: u32, record: u32) -> Option<String> {
    let fields = record_fields(ctx, record)?;
    match on_session(ctx, session, Request::Format(fields.clone())) {
        Some(reply) => Some(reply.text()),
        None => Some(format_fields(&fields, None)),
    }
}

/// A record's fields formatted (field 0 the template), with `session`'s
/// properties.
fn format_fields(fields: &[Field], session: Option<&Session>) -> String {
    let template = fields.first().map(field_text).unwrap_or_default();
    let template = if template.is_empty() {
        (1..fields.len()).map(|i| format!("{i}: [{i}] ")).collect()
    } else {
        template
    };
    super::format::format(&template, &|name: &str| {
        if let Ok(index) = name.parse::<usize>() {
            return fields.get(index).map(field_text);
        }
        session.map(|s| s.format(&format!("[{name}]")))
    })
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let wide = !name.ends_with('A');
    // The program's strings, buffers and outs whole: a 64-bit program's
    // may be above 4 GiB (#2028). `args` stay for handles and values.
    let w = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let mut sys = OtwSystem { ctx };
    if std::env::var_os("OTW_TRACE_MSI").is_some() {
        eprintln!("[msi] {name}");
    }
    let value = match name {
        // ── Handles and records ──
        "MsiCloseHandle" => {
            let known = ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.remove(&args[0]).is_some();
            if known || args[0] == 0 { ERROR_SUCCESS } else { ERROR_INVALID_HANDLE }
        }
        "MsiCloseAllHandles" => {
            ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.retain(|_, h| matches!(h, Handle::Session(_) | Handle::Remote(_)));
            0
        }
        // At most 65535 fields, as on Windows (NULL past them): the count
        // is the program's (#348).
        "MsiCreateRecord" if args[0] > 0xFFFF => 0,
        "MsiCreateRecord" => new_handle(ctx, Handle::Record(vec![Field::Null; args[0] as usize + 1])),
        "MsiRecordGetFieldCount" => match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&args[0]) {
            Some(Handle::Record(fields)) => fields.len() as u32 - 1,
            _ => u32::MAX,
        },
        "MsiRecordGetInteger" => match record_field(ctx, args[0], args[1]) {
            Some(Field::Int(v)) => v as u32,
            Some(Field::Str(s)) => s.trim().parse::<i32>().map(|v| v as u32).unwrap_or(0x8000_0000),
            _ => 0x8000_0000, // MSI_NULL_INTEGER
        },
        // A field's size: an integer's 4 bytes (2 for a short one is not
        // told apart), a string's characters, 0 for NULL.
        "MsiRecordDataSize" => match record_field(ctx, args[0], args[1]) {
            Some(Field::Int(_)) => 4,
            Some(Field::Str(text)) => text.encode_utf16().count() as u32,
            _ => 0,
        },
        "MsiRecordIsNull" => u32::from(matches!(record_field(ctx, args[0], args[1]), Some(Field::Null) | None)),
        "MsiRecordGetStringW" | "MsiRecordGetStringA" => match record_field(ctx, args[0], args[1]) {
            Some(field) => give_text(memory, &field_text(&field), w(2), w(3), wide),
            None => ERROR_INVALID_HANDLE,
        },
        "MsiRecordSetStringW" | "MsiRecordSetStringA" | "MsiRecordSetInteger" => {
            let value = match name {
                "MsiRecordSetInteger" => Field::Int(args[2] as i32),
                _ => match read_text(memory, w(2), wide) {
                    text if text.is_empty() => Field::Null,
                    text => Field::Str(text),
                },
            };
            match ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.get_mut(&args[0]) {
                Some(Handle::Record(fields)) => {
                    let index = args[1] as usize;
                    if index >= fields.len() {
                        ERROR_INVALID_PARAMETER
                    } else {
                        fields[index] = value;
                        ERROR_SUCCESS
                    }
                }
                _ => ERROR_INVALID_HANDLE,
            }
        }
        "MsiRecordClearData" => match ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.get_mut(&args[0]) {
            Some(Handle::Record(fields)) => {
                fields.iter_mut().for_each(|f| *f = Field::Null);
                ERROR_SUCCESS
            }
            _ => ERROR_INVALID_HANDLE,
        },
        // (session, record, buffer, &length)
        "MsiFormatRecordW" | "MsiFormatRecordA" => match format_record(ctx, args[0], args[1]) {
            Some(text) => give_text(memory, &text, w(2), w(3), wide),
            None => ERROR_INVALID_HANDLE,
        },
        // ── The user interface ──
        "MsiSetInternalUI" => {
            let mut shared = ctx.shared.borrow_mut();
            let previous = shared.ext.get_mut::<MsiState>().ui_level.unwrap_or(1);
            // INSTALLUILEVEL_NOCHANGE keeps it.
            if args[0] != 0 {
                shared.ext.get_mut::<MsiState>().ui_level = Some(args[0]);
            }
            previous
        }
        // (handler, filter, context): the previous handler, at its whole
        // address (a 64-bit program's above 4 GiB, not the thunk OTW
        // calls it through).
        "MsiSetExternalUIW" | "MsiSetExternalUIA" => {
            let context = w(2);
            let previous = {
                let mut shared = ctx.shared.borrow_mut();
                let previous = shared.ext.get_mut::<MsiState>().external.filter(|e| !e.record).map_or(0, |e| e.handler);
                shared.ext.get_mut::<MsiState>().external = (args[0] != 0).then_some(External { handler: args[0], filter: args[1], context, record: false });
                previous
            };
            let whole = crate::win32::x64::code_target(ctx, previous);
            return Some(ApiOutcome { wide: Some(whole), ..ApiOutcome::new(previous, count) });
        }
        // (handler, filter, context, &previous)
        "MsiSetExternalUIRecord" => {
            // (&previous whole, and a pointer: 8 bytes in a 64-bit
            // program, the handler's whole address; 4 were written.)
            let previous_at = w(3);
            let previous = ctx.shared.borrow().ext.find::<MsiState>().and_then(|s| s.external).filter(|e| e.record).map_or(0, |e| e.handler);
            if previous_at != 0 {
                let _ = memory.write_ptr_at(previous_at, crate::win32::x64::code_target(ctx, previous));
            }
            let context = w(2);
            let mut shared = ctx.shared.borrow_mut();
            shared.ext.get_mut::<MsiState>().external = (args[0] != 0).then_some(External { handler: args[0], filter: args[1], context, record: true });
            ERROR_SUCCESS
        }
        // (mode, file, attributes)
        "MsiEnableLogW" | "MsiEnableLogA" => {
            let path = read_text(memory, w(1), wide);
            ctx.shared.borrow_mut().ext.get_mut::<MsiState>().log = (args[0] != 0 && !path.is_empty()).then_some(path);
            ERROR_SUCCESS
        }
        // ── Installing ──
        "MsiInstallProductW" | "MsiConfigureProductExW" | "MsiConfigureProductW" => jobs::call_directly(ctx, memory, name, args),
        "MsiInstallProductA" => {
            let (path, command) = (read_text(memory, w(0), false), read_text(memory, w(1), false));
            install_package(ctx, memory, &path, &command, None)
        }
        // ── What is installed ──
        "MsiQueryProductStateW" | "MsiQueryProductStateA" => {
            let code = read_text(memory, w(0), wide);
            if products::is_installed(&mut sys, &code) { INSTALLSTATE_DEFAULT } else { INSTALLSTATE_UNKNOWN }
        }
        // (product, property, buffer, &length)
        "MsiGetProductInfoW" | "MsiGetProductInfoA" => {
            let (code, property) = (read_text(memory, w(0), wide), read_text(memory, w(1), wide));
            if !products::is_installed(&mut sys, &code) {
                ERROR_UNKNOWN_PRODUCT
            } else {
                match products::info(&mut sys, &code, &property) {
                    Some(value) => give_text(memory, &value, w(2), w(3), wide),
                    None => ERROR_UNKNOWN_PROPERTY,
                }
            }
        }
        // (product, user SID, context, property, buffer, &length)
        "MsiGetProductInfoExW" => {
            let (code, property) = (read_text(memory, w(0), true), read_text(memory, w(3), true));
            if !products::is_installed(&mut sys, &code) {
                ERROR_UNKNOWN_PRODUCT
            } else {
                match products::info(&mut sys, &code, &property) {
                    Some(value) => give_text(memory, &value, w(4), w(5), true),
                    None => ERROR_UNKNOWN_PROPERTY,
                }
            }
        }
        // (upgrade code, reserved, index, buffer of 39)
        "MsiEnumRelatedProductsW" | "MsiEnumRelatedProductsA" => {
            let upgrade = read_text(memory, w(0), wide);
            match products::related(&mut sys, &upgrade).get(args[2] as usize) {
                Some(code) => {
                    // (Nothing at address 0: a DWORD was written there.)
                    write_guid(memory, code, w(3), wide);
                    ERROR_SUCCESS
                }
                None => ERROR_NO_MORE_ITEMS,
            }
        }
        // (index, buffer of 39)
        "MsiEnumProductsW" | "MsiEnumProductsA" => match products::all(&mut sys).get(args[0] as usize) {
            Some(code) => {
                write_guid(memory, code, w(1), wide);
                ERROR_SUCCESS
            }
            None => ERROR_NO_MORE_ITEMS,
        },
        // (product, user SID, contexts, index, buffer, &context, SID, &SID length)
        "MsiEnumProductsExW" => {
            let wanted = read_text(memory, w(0), true);
            let all = products::all(&mut sys);
            let list: Vec<String> = all.into_iter().filter(|c| wanted.is_empty() || c.eq_ignore_ascii_case(&wanted)).collect();
            match list.get(args[3] as usize) {
                Some(code) => {
                    let (buffer, context, sid_length) = (w(4), w(5), w(7));
                    if buffer != 0 {
                        write_guid(memory, code, buffer, true);
                    }
                    if context != 0 {
                        // MSIINSTALLCONTEXT_MACHINE (4) or USERUNMANAGED (2).
                        let machine = products::per_machine(&mut sys, code);
                        let _ = memory.write_u32_at(context, if machine { 4 } else { 2 });
                    }
                    if sid_length != 0 {
                        let _ = memory.write_u32_at(sid_length, 0);
                    }
                    ERROR_SUCCESS
                }
                None => ERROR_NO_MORE_ITEMS,
            }
        }
        // (product, component, buffer, &length): an install state.
        "MsiGetComponentPathW" => {
            let (code, component) = (read_text(memory, w(0), true), read_text(memory, w(1), true));
            match products::component(&mut sys, &component, Some(&code)) {
                Some((_, path)) => {
                    let _ = give_text(memory, &path, w(2), w(3), true);
                    if path.is_empty() || sys.exists(&path) || path.starts_with(|c: char| c.is_ascii_digit()) { INSTALLSTATE_LOCAL } else { INSTALLSTATE_ABSENT }
                }
                None => INSTALLSTATE_UNKNOWN,
            }
        }
        // (component, buffer, &length)
        "MsiLocateComponentW" => {
            let component = read_text(memory, w(0), true);
            match products::component(&mut sys, &component, None) {
                Some((_, path)) => {
                    let _ = give_text(memory, &path, w(1), w(2), true);
                    INSTALLSTATE_LOCAL
                }
                None => INSTALLSTATE_UNKNOWN,
            }
        }
        // (product, feature)
        "MsiQueryFeatureStateW" => {
            let (code, feature) = (read_text(memory, w(0), true), read_text(memory, w(1), true));
            if !products::is_installed(&mut sys, &code) {
                INSTALLSTATE_UNKNOWN
            } else if products::feature(&mut sys, &code, &feature) {
                INSTALLSTATE_LOCAL
            } else {
                INSTALLSTATE_ABSENT
            }
        }
        // No patches are installed.
        "MsiRemovePatchesW" | "MsiGetPatchInfoExW" => ERROR_UNKNOWN_PATCH,
        "MsiDetermineApplicablePatchesW" | "MsiDeterminePatchSequenceW" | "MsiSourceListAddSourceExW" => ERROR_SUCCESS,
        // ── A session, for custom actions ──
        // (session, name, buffer, &length)
        "MsiGetPropertyW" | "MsiGetPropertyA" => match on_session(ctx, args[0], Request::Property(read_text(memory, w(1), wide))) {
            Some(value) => give_text(memory, &value.text(), w(2), w(3), wide),
            None => ERROR_INVALID_HANDLE,
        },
        "MsiSetPropertyW" | "MsiSetPropertyA" => {
            let (property, value) = (read_text(memory, w(1), wide), read_text(memory, w(2), wide));
            on_session(ctx, args[0], Request::SetProperty(property, value)).map_or(ERROR_INVALID_HANDLE, |reply| reply.number())
        }
        // (session, mode)
        "MsiGetMode" => on_session(ctx, args[0], Request::Mode(args[1])).map_or(0, |reply| reply.number()),
        "MsiSetMode" => ERROR_SUCCESS,
        "MsiGetLanguage" => 1033,
        // (session): a handle to its database, 0 for no session.
        "MsiGetActiveDatabase" => match session_target(ctx, args[0]) {
            Some(target) => new_handle(ctx, Handle::Database(target)),
            None => 0,
        },
        // (database, query, &view)
        "MsiDatabaseOpenViewW" | "MsiDatabaseOpenViewA" => {
            let (query, view_at) = (read_text(memory, w(1), wide), w(2));
            let target = match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&args[0]) {
                Some(Handle::Database(target)) => Some(target.clone()),
                _ => None,
            };
            let code = match &target {
                None => ERROR_INVALID_HANDLE,
                Some(_) if view_at == 0 => ERROR_INVALID_PARAMETER,
                Some(target) => ask(ctx, target, Request::Check(query.clone())).map_or(ERROR_INVALID_HANDLE, |reply| reply.number()),
            };
            if std::env::var_os("OTW_TRACE_MSI").is_some() {
                eprintln!("[msi] {name} {query:?}: {code}");
            }
            if code == ERROR_SUCCESS {
                let view = new_handle(ctx, Handle::View(View { target: target.expect("checked"), query, rows: None, columns: Vec::new() }));
                let _ = memory.write_u32_at(view_at, view);
            }
            code
        }
        // (view, parameters record or 0)
        "MsiViewExecute" => {
            let parameters = record_fields(ctx, args[1]).map(|fields| fields.into_iter().skip(1).collect()).unwrap_or_default();
            let view = match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&args[0]) {
                Some(Handle::View(view)) => Some((view.target.clone(), view.query.clone())),
                _ => None,
            };
            match view {
                None => ERROR_INVALID_HANDLE,
                Some((target, query)) => match ask(ctx, &target, Request::Query(query.clone(), parameters)) {
                    Some(Reply::Rows(rows)) => {
                        if std::env::var_os("OTW_TRACE_MSI").is_some() {
                            eprintln!("[msi] {query:?}: {} rows {:?}", rows.rows.len(), rows.rows.iter().take(8).collect::<Vec<_>>());
                        }
                        if let Some(Handle::View(view)) = ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.get_mut(&args[0]) {
                            view.rows = Some(rows.rows.into());
                            view.columns = rows.columns;
                        }
                        ERROR_SUCCESS
                    }
                    Some(reply) => match reply.number() {
                        ERROR_SUCCESS => ERROR_FUNCTION_FAILED,
                        code => code,
                    },
                    None => ERROR_INVALID_HANDLE,
                },
            }
        }
        // (view, &record): the next row as a record of its own.
        "MsiViewFetch" => {
            let next = match ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.get_mut(&args[0]) {
                Some(Handle::View(view)) => match view.rows.as_mut() {
                    None => Err(ERROR_FUNCTION_FAILED),
                    Some(rows) => rows.pop_front().ok_or(ERROR_NO_MORE_ITEMS),
                },
                _ => Err(ERROR_INVALID_HANDLE),
            };
            let record_at = w(1);
            match next {
                _ if record_at == 0 => ERROR_INVALID_PARAMETER,
                Ok(row) => {
                    let mut fields = vec![Field::Null];
                    fields.extend(row);
                    let record = new_handle(ctx, Handle::Record(fields));
                    let _ = memory.write_u32_at(record_at, record);
                    ERROR_SUCCESS
                }
                Err(code) => {
                    if code == ERROR_NO_MORE_ITEMS {
                        let _ = memory.write_u32_at(record_at, 0);
                    }
                    code
                }
            }
        }
        "MsiViewClose" => match ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.get_mut(&args[0]) {
            Some(Handle::View(view)) => {
                view.rows = None;
                ERROR_SUCCESS
            }
            _ => ERROR_INVALID_HANDLE,
        },
        // (view, MSICOLINFO_NAMES 0 / MSICOLINFO_TYPES 1, &record)
        "MsiViewGetColumnInfo" => {
            let columns = match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&args[0]) {
                Some(Handle::View(view)) if view.rows.is_some() => Ok(view.columns.clone()),
                Some(Handle::View(_)) => Err(ERROR_FUNCTION_FAILED),
                _ => Err(ERROR_INVALID_HANDLE),
            };
            let record_at = w(2);
            match columns {
                Err(code) => code,
                Ok(_) if args[1] > 1 || record_at == 0 => ERROR_INVALID_PARAMETER,
                Ok(columns) => {
                    let mut fields = vec![Field::Null];
                    fields.extend(columns.into_iter().map(|c| Field::Str(if args[1] == 0 { c.name } else { c.kind })));
                    let record = new_handle(ctx, Handle::Record(fields));
                    let _ = memory.write_u32_at(record_at, record);
                    ERROR_SUCCESS
                }
            }
        }
        // (session, feature, &installed, &action)
        "MsiGetFeatureStateW" | "MsiGetFeatureStateA" => {
            let feature = read_text(memory, w(1), wide);
            give_states(ctx, memory, args[0], Request::FeatureState(feature), w(2), w(3), ERROR_UNKNOWN_FEATURE)
        }
        "MsiGetComponentStateW" | "MsiGetComponentStateA" => {
            let component = read_text(memory, w(1), wide);
            give_states(ctx, memory, args[0], Request::ComponentState(component), w(2), w(3), ERROR_UNKNOWN_COMPONENT)
        }
        // (session, feature, state)
        "MsiSetFeatureStateW" | "MsiSetFeatureStateA" => {
            let feature = read_text(memory, w(1), wide);
            on_session(ctx, args[0], Request::SetFeatureState(feature, args[2] as i32)).map_or(ERROR_INVALID_HANDLE, |reply| reply.number())
        }
        "MsiSetComponentStateW" | "MsiSetComponentStateA" => {
            let component = read_text(memory, w(1), wide);
            on_session(ctx, args[0], Request::SetComponentState(component, args[2] as i32)).map_or(ERROR_INVALID_HANDLE, |reply| reply.number())
        }
        "MsiDoActionW" => ERROR_SUCCESS,
        // (session, folder, buffer, &length)
        "MsiGetTargetPathW" | "MsiGetSourcePathW" => match on_session(ctx, args[0], Request::TargetPath(read_text(memory, w(1), true))) {
            Some(path) => give_text(memory, &path.text(), w(2), w(3), true),
            None => ERROR_INVALID_HANDLE,
        },
        "MsiEvaluateConditionW" => on_session(ctx, args[0], Request::Condition(read_text(memory, w(1), true))).map_or(3, |reply| reply.number()),
        // (session, type, record): to the log; errors return IDOK.
        "MsiProcessMessage" => {
            let fields = record_fields(ctx, args[2]).unwrap_or_default();
            match on_session(ctx, args[0], Request::Message(args[1], fields)) {
                Some(reply) => reply.number(),
                None => u32::from(args[1] & 0xFF00_0000 == MESSAGE_ERROR),
            }
        }
        "MsiGetProductCodeW" => {
            let component = read_text(memory, w(0), true);
            match products::component(&mut sys, &component, None) {
                Some((code, _)) => {
                    write_guid(memory, &code, w(1), true);
                    ERROR_SUCCESS
                }
                None => ERROR_UNKNOWN_COMPONENT,
            }
        }
        _ => {
            let _ = ERROR_FILE_NOT_FOUND;
            return None;
        }
    };
    ok(value)
}

/// A product code in its buffer of 39 characters, at the program's whole
/// address.
fn write_guid(memory: &mut dyn GuestMemory, code: &str, buffer: u64, wide: bool) {
    if wide {
        let units: Vec<u16> = code.encode_utf16().collect();
        unicode::write_wide_at(memory, buffer, &units, true);
    } else {
        let mut bytes = code.as_bytes().to_vec();
        bytes.push(0);
        let _ = memory.write_bytes_at(buffer, &bytes);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::Sparse;

    /// As on 64-bit Windows, a package's 32-bit system files go to
    /// SysWOW64 and its 64-bit ones to the system folder (#37): the x86
    /// Visual C++ runtime's DLLs no longer overwrite the x64 one's.
    #[test]
    fn the_32_bit_system_folder_is_syswow64() {
        let props = system_properties(&ApiContext::default());
        let get = |name: &str| props.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        assert_eq!(get("SystemFolder"), Some("C:\\WINDOWS\\SysWOW64\\"));
        assert_eq!(get("System64Folder"), Some("C:\\WINDOWS\\SYSTEM\\"));
    }

    #[test]
    fn command_lines_give_properties() {
        let props = parse_properties(r#"MSIFASTINSTALL="7" NOVSUI="1" REBOOT=ReallySuppress TARGETDIR="C:\My ""App""" junk"#);
        assert_eq!(
            props,
            [
                ("MSIFASTINSTALL".to_string(), "7".to_string()),
                ("NOVSUI".into(), "1".into()),
                ("REBOOT".into(), "ReallySuppress".into()),
                ("TARGETDIR".into(), "C:\\My \"App\"".into()),
            ]
        );
    }

    #[test]
    fn records_hold_and_format_fields() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        // A count past 65535 fields: NULL, not 4 billion fields of OTW's
        // memory (#348).
        assert_eq!(call(&mut memory, "MsiCreateRecord", &[0xFFFF_FFFF]), 0);
        assert_eq!(call(&mut memory, "MsiCreateRecord", &[0x1_0000]), 0);
        let record = call(&mut memory, "MsiCreateRecord", &[2]);
        assert_eq!(call(&mut memory, "MsiRecordGetFieldCount", &[record]), 2);
        unicode::write_wide(&mut memory, 0x100, &"Copying [1] to [2]".encode_utf16().collect::<Vec<_>>(), true);
        unicode::write_wide(&mut memory, 0x200, &"a.dll".encode_utf16().collect::<Vec<_>>(), true);
        assert_eq!(call(&mut memory, "MsiRecordSetStringW", &[record, 0, 0x100]), 0);
        assert_eq!(call(&mut memory, "MsiRecordSetStringW", &[record, 1, 0x200]), 0);
        assert_eq!(call(&mut memory, "MsiRecordSetInteger", &[record, 2, 42]), 0);
        assert_eq!(call(&mut memory, "MsiRecordGetInteger", &[record, 2]), 42);
        assert_eq!(call(&mut memory, "MsiRecordGetInteger", &[record, 1]), 0x8000_0000);
        // Too small, then enough.
        let _ = memory.write_u32(0x300, 4);
        assert_eq!(call(&mut memory, "MsiFormatRecordW", &[0, record, 0x400, 0x300]), ERROR_MORE_DATA);
        assert_eq!(memory.read_u32(0x300), Some(19));
        let _ = memory.write_u32(0x300, 64);
        assert_eq!(call(&mut memory, "MsiFormatRecordW", &[0, record, 0x400, 0x300]), 0);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x400)), "Copying a.dll to 42");
        assert_eq!(call(&mut memory, "MsiCloseHandle", &[record]), 0);
        assert_eq!(call(&mut memory, "MsiRecordGetFieldCount", &[record]), u32::MAX);
    }

    #[test]
    fn handlers_are_set_and_replaced() {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&mut memory, "MsiSetInternalUI", &[2, 0]), 1);
        assert_eq!(call(&mut memory, "MsiSetInternalUI", &[0, 0]), 2);
        assert_eq!(call(&mut memory, "MsiSetExternalUIW", &[0x1000, 0xFFFF_FFFF, 7]), 0);
        assert_eq!(call(&mut memory, "MsiSetExternalUIW", &[0x2000, 0xFFFF_FFFF, 7]), 0x1000);
        assert_eq!(call(&mut memory, "MsiSetExternalUIRecord", &[0x3000, 0xFFFF_FFFF, 7, 0x10]), 0);
        assert!(ctx.shared.borrow().ext.get::<MsiState>().external.unwrap().record);
    }

    /// #482: msiexec's install runs inside one call, with msiexec's lock;
    /// the desktop takes that lock to look at its windows. Now and then
    /// (every `BREATH`) the install gives it up for a moment, or the whole
    /// screen froze while LibreOffice installed.
    #[test]
    fn msiexecs_install_lets_the_desktop_in_now_and_then() {
        let ctx = ApiContext::default();
        let (_hold, _) = crate::win32::slow::testing::enter(&ctx, "msiexec");
        let mut memory = Sparse::new(4);
        let mut breathed = None;
        let mut sys = Showing { sys: OtwSystem { ctx: &ctx }, memory: &mut memory, ui: None, breathed: &mut breathed };
        sys.breathe();
        assert_eq!(crate::win32::slow::take_released(), [true], "given up");
        assert!(crate::kernel::lock::holding(), "and taken back");
        sys.breathe();
        assert!(crate::win32::slow::take_released().is_empty(), "not again so soon");
        std::thread::sleep(BREATH);
        sys.breathe();
        assert_eq!(crate::win32::slow::take_released(), [true]);
    }

    /// #482: msiexec's box after a failed install says what stopped it
    /// (Windows Installer's own error: "Out of disk space -- ..."), not
    /// only its number.
    #[test]
    fn an_install_that_stops_leaves_its_error_for_msiexec() {
        let drive = crate::win32::crt::TestDir::drive("msi-error");
        std::fs::write(drive.join("app.msi"), super::super::testing::package(super::super::testing::PRODUCT, "1.0", true)).unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        // Its launch condition fails: VersionNT >= 501.
        assert_eq!(install_package(&ctx, &mut memory, "C:\\app.msi", "VersionNT=400", None), engine::ERROR_INSTALL_FAILURE);
        let error = take_error(&ctx).expect("an error");
        assert!(error.ends_with("needs Windows XP."), "{error}");
        assert_eq!(take_error(&ctx), None, "once");
        assert_eq!(install_package(&ctx, &mut memory, "C:\\app.msi", "", None), ERROR_SUCCESS);
        assert_eq!(take_error(&ctx), None);
    }

    /// The Visual C++ redistributable's bundle asks Windows Installer
    /// what is there before it plans (Burn's "Detected package:
    /// vcRuntimeMinimum_x64, state: Present" on a second run): the
    /// product's state, its version and the products of its upgrade code,
    /// read from what the install registered on the drive; the install
    /// put the runtime's DLL in the system folder and its key in the
    /// registry, and removing the product by its code (`/uninstall`)
    /// takes all of it away again.
    #[test]
    fn an_installed_product_is_found_through_the_api_and_gone_once_removed() {
        use super::super::testing::{package, PRODUCT, UPGRADE};
        const KEY: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Runtimes\\x64";
        let drive = crate::win32::crt::TestDir::drive("msi-detect");
        std::fs::write(drive.join("runtime.msi"), package(PRODUCT, "14.44.35211", true)).unwrap();
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, name, args).unwrap().value;
        let read = |memory: &mut Sparse, at: u32| String::from_utf16_lossy(&unicode::read_wstr(memory, at));
        const CODE: u32 = 0x100;
        const PROPERTY: u32 = 0x200;
        const RELATED: u32 = 0x300;
        const BUFFER: u32 = 0x400;
        const LENGTH: u32 = 0x600;
        for (at, text) in [(CODE, PRODUCT), (PROPERTY, "VersionString"), (RELATED, UPGRADE)] {
            unicode::write_wide(&mut memory, at, &text.encode_utf16().collect::<Vec<_>>(), true);
        }
        let system = drive.join("WINDOWS/SYSTEM/runtime.dll");
        let absent = |memory: &mut Sparse| {
            assert_eq!(call(memory, "MsiQueryProductStateW", &[CODE]), INSTALLSTATE_UNKNOWN);
            let _ = memory.write_u32(LENGTH, 64);
            assert_eq!(call(memory, "MsiGetProductInfoW", &[CODE, PROPERTY, BUFFER, LENGTH]), ERROR_UNKNOWN_PRODUCT);
            assert_eq!(call(memory, "MsiEnumRelatedProductsW", &[RELATED, 0, 0, BUFFER]), ERROR_NO_MORE_ITEMS);
            assert!(!system.exists());
            assert_eq!(crate::win32::registry::query(KEY, "Installed"), None);
        };
        absent(&mut memory);

        assert_eq!(install_package(&ctx, &mut memory, "C:\\runtime.msi", "", None), ERROR_SUCCESS);
        assert_eq!(std::fs::read(&system).unwrap(), b"MZ v1.0");
        assert_eq!(crate::win32::registry::query(KEY, "Installed").map(|(_, data)| data), Some(1u32.to_le_bytes().to_vec()));
        let version = crate::win32::registry::query(KEY, "Version").expect("the runtime's version").1;
        assert!(String::from_utf8_lossy(&version).starts_with("v14.44.35211"));
        assert_eq!(call(&mut memory, "MsiQueryProductStateW", &[CODE]), INSTALLSTATE_DEFAULT);
        // Too small a buffer says how much it takes; then the version.
        let _ = memory.write_u32(LENGTH, 4);
        assert_eq!(call(&mut memory, "MsiGetProductInfoW", &[CODE, PROPERTY, BUFFER, LENGTH]), ERROR_MORE_DATA);
        assert_eq!(memory.read_u32(LENGTH), Some(11));
        let _ = memory.write_u32(LENGTH, 64);
        assert_eq!(call(&mut memory, "MsiGetProductInfoW", &[CODE, PROPERTY, BUFFER, LENGTH]), ERROR_SUCCESS);
        assert_eq!(read(&mut memory, BUFFER), "14.44.35211");
        assert_eq!(call(&mut memory, "MsiEnumRelatedProductsW", &[RELATED, 0, 0, BUFFER]), ERROR_SUCCESS);
        assert_eq!(read(&mut memory, BUFFER), PRODUCT);
        assert_eq!(call(&mut memory, "MsiEnumRelatedProductsW", &[RELATED, 0, 1, BUFFER]), ERROR_NO_MORE_ITEMS);
        // Installed again over itself: still there, once.
        assert_eq!(install_package(&ctx, &mut memory, "C:\\runtime.msi", "", None), ERROR_SUCCESS);
        assert_eq!(call(&mut memory, "MsiEnumRelatedProductsW", &[RELATED, 0, 1, BUFFER]), ERROR_NO_MORE_ITEMS);

        assert_eq!(remove_product(&ctx, &mut memory, PRODUCT, "", None), ERROR_SUCCESS);
        absent(&mut memory);
        assert_eq!(remove_product(&ctx, &mut memory, PRODUCT, "", None), ERROR_UNKNOWN_PRODUCT);
    }

    /// What a custom action server (a thread here) does with the session
    /// handle it was given, and how it ends.
    struct Server {
        exit: u32,
        started: RefCell<Vec<(String, String)>>,
        /// What its calls came to.
        answers: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl crate::win32::Launcher for Server {
        fn start(&self, _parent: &ApiContext, path: &[u8], command_line: &[u8], _directory: &[u8], _options: crate::win32::LaunchOptions) -> Result<u32, String> {
            let line = String::from_utf8_lossy(command_line).into_owned();
            self.started.borrow_mut().push((String::from_utf8_lossy(path).into_owned(), line.clone()));
            let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
            let (exit, answers) = (self.exit, self.answers.clone());
            std::thread::spawn(move || {
                let arguments = line.split_once(" -Embedding").map(|(_, rest)| format!("-Embedding{rest}")).unwrap_or_default();
                let mut got = Vec::new();
                if let Some((id, _dll, _function)) = super::super::server::parse(&arguments) {
                    let ctx = ApiContext::default();
                    let mut m = Sparse::new(4);
                    let handle = new_handle(&ctx, Handle::Remote(id));
                    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
                    let wide = |m: &mut Sparse, at: u32, text: &str| unicode::write_wide(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
                    let read = |m: &mut Sparse, at: u32| String::from_utf16_lossy(&unicode::read_wstr(m, at));
                    wide(&mut m, 0x100, "GREETING");
                    let _ = m.write_u32(0x300, 64);
                    got.push(format!("{} {}", call(&mut m, "MsiGetPropertyW", &[handle, 0x100, 0x400, 0x300]), read(&mut m, 0x400)));
                    let _ = m.write_u32(0x300, 4);
                    got.push(format!("{} {:?}", call(&mut m, "MsiGetPropertyW", &[handle, 0x100, 0x400, 0x300]), m.read_u32(0x300)));
                    wide(&mut m, 0x100, "FROMSERVER");
                    wide(&mut m, 0x200, "yes");
                    got.push(call(&mut m, "MsiSetPropertyW", &[handle, 0x100, 0x200]).to_string());
                    got.push(call(&mut m, "MsiGetMode", &[handle, 3]).to_string());
                    wide(&mut m, 0x100, "FROMSERVER = \"yes\" AND GREETING");
                    got.push(call(&mut m, "MsiEvaluateConditionW", &[handle, 0x100]).to_string());
                    wide(&mut m, 0x100, "APPDIR");
                    let _ = m.write_u32(0x300, 64);
                    got.push(format!("{} {}", call(&mut m, "MsiGetTargetPathW", &[handle, 0x100, 0x400, 0x300]), read(&mut m, 0x400)));
                    let record = call(&mut m, "MsiCreateRecord", &[1]);
                    wide(&mut m, 0x100, "From the server: [ProductName] [1]");
                    wide(&mut m, 0x200, "x");
                    call(&mut m, "MsiRecordSetStringW", &[record, 0, 0x100]);
                    call(&mut m, "MsiRecordSetStringW", &[record, 1, 0x200]);
                    let _ = m.write_u32(0x300, 64);
                    got.push(format!("{} {}", call(&mut m, "MsiFormatRecordW", &[handle, record, 0x400, 0x300]), read(&mut m, 0x400)));
                    got.push(call(&mut m, "MsiProcessMessage", &[handle, MESSAGE_INFO, record]).to_string());
                    got.push(call(&mut m, "MsiProcessMessage", &[handle, MESSAGE_ERROR, record]).to_string());
                    // The package's tables and the session's states (#667).
                    got.extend(ask_tables(&ctx, &mut m, handle));
                }
                *answers.lock().unwrap() = got;
                crate::win32::kobj::with(|k| k.processes.get_mut(&pid).unwrap().exit = Some(exit));
                crate::win32::kobj::notify();
            });
            Ok(pid)
        }
    }

    /// A package whose DLL custom action ServerAction (in its Binary
    /// table, `dll`) runs before the registry is written; the registry
    /// keeps what it set FROMSERVER to.
    pub(super) fn package_with_dll_action(code: &str, dll: Vec<u8>) -> Vec<u8> {
        use super::super::testing::{i, s};
        super::super::testing::package_with(code, "1.0", true, true, |tables, streams| {
            for (name, _, rows) in tables.iter_mut() {
                match *name {
                    "InstallExecuteSequence" => rows.push(vec![s("ServerAction"), s(""), i(4500)]),
                    "CustomAction" => rows.push(vec![s("ServerAction"), i(1), s("ActionDll"), s("Entry")]),
                    "Registry" => rows.push(vec![s("regFromServer"), i(2), s("SOFTWARE\\OTW660"), s("FromServer"), s("[FROMSERVER]"), s("Keys")]),
                    _ => {}
                }
            }
            streams.push(("Binary.ActionDll", dll));
        })
    }

    /// #660: a DLL custom action whose DLL is not as wide as the process
    /// that installs runs in Windows Installer's custom action server of
    /// the DLL's width (System32's msiexec for a 64-bit DLL, SysWOW64's for
    /// a 32-bit one); what it asks of its session handle there
    /// (MsiGetProperty, MsiSetProperty, MsiGetMode, MsiEvaluateCondition,
    /// MsiGetTargetPath, MsiFormatRecord, MsiProcessMessage) reaches the
    /// install session, and the server's exit code is the action's result.
    #[test]
    fn a_dll_custom_action_of_the_other_width_runs_in_a_server() {
        let drive = crate::win32::crt::TestDir::drive("msi-ca-server");
        let wide = crate::win32::spawn::stub_program_x64_for("OTW_Nothing", 2);
        let narrow = crate::win32::spawn::stub_program("OTW_Nothing");
        std::fs::write(drive.join("wide.msi"), package_with_dll_action(super::super::testing::PRODUCT, wide.clone())).unwrap();
        std::fs::write(drive.join("narrow.msi"), package_with_dll_action("{66066066-0660-4660-8660-066006600660}", narrow.clone())).unwrap();
        // A 32-bit msiexec, a 64-bit DLL.
        let server = std::rc::Rc::new(Server { exit: 0, started: RefCell::new(Vec::new()), answers: Default::default() });
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(server.clone()));
        ctx.shared.borrow_mut().ext.get_mut::<MsiState>().log = Some("C:\\msi.log".into());
        let mut memory = Sparse::new(4);
        assert_eq!(install_package(&ctx, &mut memory, "C:\\wide.msi", "", None), ERROR_SUCCESS);
        let started = server.started.borrow().clone();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].0, "C:\\WINDOWS\\SYSTEM\\msiexec.exe");
        assert!(started[0].1.starts_with("\"C:\\WINDOWS\\SYSTEM\\msiexec.exe\" -Embedding "), "{}", started[0].1);
        assert!(started[0].1.ends_with(".tmp\" Entry"), "{}", started[0].1);
        let answers = server.answers.lock().unwrap().clone();
        assert_eq!(answers.len(), 9 + TABLE_ANSWERS.len(), "{answers:?}");
        assert_eq!(answers[9..], TABLE_ANSWERS, "through the server as in the process");
        assert_eq!(answers[0], "0 Hello Test Runtime");
        assert_eq!(answers[1], "234 Some(18)", "too small: ERROR_MORE_DATA and the length");
        assert_eq!(answers[2], "0");
        assert_eq!(answers[3], "0", "not removing");
        assert_eq!(answers[4], "1", "the property it set, and the session's");
        assert!(answers[5].starts_with("0 ") && answers[5].ends_with("Test App\\"), "{}", answers[5]);
        assert_eq!(answers[6], "0 From the server: Test Runtime x");
        assert_eq!((answers[7].as_str(), answers[8].as_str()), ("0", "1"), "IDOK for an error");
        let (_, value) = crate::win32::registry::query("HKEY_LOCAL_MACHINE\\SOFTWARE\\OTW660", "FromServer").expect("written");
        assert_eq!(String::from_utf8_lossy(&value).trim_end_matches('\0'), "yes");
        let log = std::fs::read_to_string(drive.join("msi.log")).unwrap();
        assert!(log.contains("From the server: Test Runtime x"), "{log}");
        // A 64-bit msiexec, a 32-bit DLL: SysWOW64's server; it fails.
        let server = std::rc::Rc::new(Server { exit: 1603, started: RefCell::new(Vec::new()), answers: Default::default() });
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(server.clone()));
        assert_eq!(install_package(&ctx, &mut memory, "C:\\narrow.msi", "", None), engine::ERROR_INSTALL_FAILURE);
        assert_eq!(server.started.borrow()[0].0, "C:\\WINDOWS\\SysWOW64\\msiexec.exe");
        // A DLL as wide as the process loads in it: no server.
        let ctx = ApiContext::default();
        std::fs::write(drive.join("A.DLL"), &narrow).unwrap();
        std::fs::write(drive.join("B.DLL"), &wide).unwrap();
        for windows95 in [false, true] {
            assert_eq!(super::super::server::server_width(&ctx, "C:\\A.DLL", false, windows95), None);
            assert_eq!(super::super::server::server_width(&ctx, "C:\\B.DLL", false, windows95), Some(true));
            assert_eq!(super::super::server::server_width(&ctx, "C:\\A.DLL", true, windows95), Some(false));
            assert_eq!(super::super::server::server_width(&ctx, "C:\\B.DLL", true, windows95), None);
            assert_eq!(super::super::server::server_width(&ctx, "C:\\MISSING.DLL", true, windows95), None);
        }
        // #689: a 32-bit DLL built for Windows NT, in a 32-bit process told
        // Windows 95: SysWOW64's server, where it is NT's; in a 32-bit
        // process for NT (or the 64-bit one's server) it loads in place.
        std::fs::write(drive.join("NT.DLL"), crate::win32::spawn::as_wow64_program(narrow.clone())).unwrap();
        assert_eq!(super::super::server::server_width(&ctx, "C:\\NT.DLL", false, true), Some(false));
        assert_eq!(super::super::server::server_width(&ctx, "C:\\NT.DLL", false, false), None);
        assert_eq!(super::super::server::server_width(&ctx, "C:\\NT.DLL", true, false), Some(false));
        std::fs::write(drive.join("nt.msi"), package_with_dll_action("{68968968-0689-4689-8689-068906890689}", crate::win32::spawn::as_wow64_program(narrow.clone()))).unwrap();
        let server = std::rc::Rc::new(Server { exit: 0, started: RefCell::new(Vec::new()), answers: Default::default() });
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(server.clone()));
        assert_eq!(install_package(&ctx, &mut memory, "C:\\nt.msi", "", None), ERROR_SUCCESS);
        assert_eq!(server.started.borrow().len(), 1);
        assert_eq!(server.started.borrow()[0].0, "C:\\WINDOWS\\SysWOW64\\msiexec.exe");
    }

    /// What [`ask_tables`] comes to on the test package's session, during
    /// its install (after CostFinalize).
    const TABLE_ANSWERS: [&str; 15] = [
        "database",
        "open 0",
        "execute 0",
        "rows Main 1 | Never 0",
        "columns Feature,Level",
        "fetch after close 1627",
        "bad 1615 1615 1615",
        "open A 0, Main",
        "Main 0 2 3",
        "Never 0 2 -1",
        "Nope 1606",
        "Runtime 0 2 3",
        "set Never 0, 0 2 3",
        "set Never 87, Nope 1606",
        "closed 0 0 6",
    ];

    /// A DLL custom action's queries of its session's database
    /// (MsiGetActiveDatabase, MsiDatabaseOpenView, MsiViewExecute with
    /// parameters, MsiViewFetch, MsiRecordGet*, MsiViewGetColumnInfo,
    /// MsiViewClose, MsiCloseHandle) and its feature and component states
    /// (MsiGetFeatureState, MsiSetFeatureState, MsiGetComponentState), as
    /// LibreOffice's SelectLanguage and PrepRegUnregDLLs make them (#667).
    fn ask_tables(ctx: &ApiContext, m: &mut Sparse, session: u32) -> Vec<String> {
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, m, name, args).unwrap().value;
        let wide = |m: &mut Sparse, at: u32, text: &str| unicode::write_wide(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
        let string = |m: &mut Sparse, record: u32, field: u32| {
            let _ = m.write_u32(0x3F0, 64);
            call(m, "MsiRecordGetStringW", &[record, field, 0x3800, 0x3F0]);
            String::from_utf16_lossy(&unicode::read_wstr(m, 0x3800))
        };
        let mut got = Vec::new();
        let db = call(m, "MsiGetActiveDatabase", &[session]);
        got.push(if db != 0 { "database".to_string() } else { "no database".into() });
        wide(m, 0x3000, "SELECT `Feature`, `Level` FROM `Feature` WHERE `Level` >= ? ORDER BY `Feature`");
        got.push(format!("open {}", call(m, "MsiDatabaseOpenViewW", &[db, 0x3000, 0x3400])));
        let view = m.read_u32(0x3400).unwrap();
        let parameters = call(m, "MsiCreateRecord", &[1]);
        call(m, "MsiRecordSetInteger", &[parameters, 1, 0]);
        got.push(format!("execute {}", call(m, "MsiViewExecute", &[view, parameters])));
        let mut rows = Vec::new();
        while call(m, "MsiViewFetch", &[view, 0x3404]) == 0 {
            let record = m.read_u32(0x3404).unwrap();
            rows.push(format!("{} {}", string(m, record, 1), call(m, "MsiRecordGetInteger", &[record, 2])));
            call(m, "MsiCloseHandle", &[record]);
        }
        got.push(format!("rows {}", rows.join(" | ")));
        call(m, "MsiViewGetColumnInfo", &[view, 0, 0x3408]);
        let names = m.read_u32(0x3408).unwrap();
        got.push(format!("columns {},{}", string(m, names, 1), string(m, names, 2)));
        call(m, "MsiViewClose", &[view]);
        got.push(format!("fetch after close {}", call(m, "MsiViewFetch", &[view, 0x3404])));
        let mut bad = Vec::new();
        for query in ["SELECT FROM", "SELECT `Feature` FROM `Nothing`", "UPDATE `Feature` SET `Level` = 1"] {
            wide(m, 0x3000, query);
            bad.push(call(m, "MsiDatabaseOpenViewW", &[db, 0x3000, 0x3400]).to_string());
        }
        got.push(format!("bad {}", bad.join(" ")));
        let _ = m.write_bytes(0x3000, b"SELECT Feature FROM Feature WHERE Feature_Parent IS NULL AND Level = 1\0");
        let open = call(m, "MsiDatabaseOpenViewA", &[db, 0x3000, 0x3400]);
        let view = m.read_u32(0x3400).unwrap();
        call(m, "MsiViewExecute", &[view, 0]);
        call(m, "MsiViewFetch", &[view, 0x3404]);
        let record = m.read_u32(0x3404).unwrap();
        got.push(format!("open A {open}, {}", string(m, record, 1)));
        let state = |m: &mut Sparse, api: &str, name: &str| {
            wide(m, 0x3000, name);
            let _ = m.write_u32(0x3410, 0xAAAA);
            let _ = m.write_u32(0x3414, 0xAAAA);
            let code = call(m, api, &[session, 0x3000, 0x3410, 0x3414]);
            if code != 0 {
                return format!("{name} {code}");
            }
            format!("{name} {code} {} {}", m.read_u32(0x3410).unwrap() as i32, m.read_u32(0x3414).unwrap() as i32)
        };
        got.push(state(m, "MsiGetFeatureStateW", "Main"));
        got.push(state(m, "MsiGetFeatureStateW", "Never"));
        got.push(state(m, "MsiGetFeatureStateW", "Nope"));
        got.push(state(m, "MsiGetComponentStateW", "Runtime"));
        wide(m, 0x3100, "Never");
        let set = call(m, "MsiSetFeatureStateW", &[session, 0x3100, 3]);
        got.push(format!("set Never {set}, {}", state(m, "MsiGetFeatureStateW", "Never").trim_start_matches("Never ")));
        let invalid = call(m, "MsiSetFeatureStateW", &[session, 0x3100, 99]);
        wide(m, 0x3100, "Nope");
        got.push(format!("set Never {invalid}, Nope {}", call(m, "MsiSetFeatureStateW", &[session, 0x3100, 3])));
        got.push(format!("closed {} {} {}", call(m, "MsiCloseHandle", &[view]), call(m, "MsiCloseHandle", &[db]), call(m, "MsiCloseHandle", &[db])));
        got
    }

    /// #667: in the process that installs, a DLL custom action's session
    /// handle reads the package's tables and states directly.
    #[test]
    fn a_custom_action_reads_its_sessions_tables_and_states() {
        let mut sys = super::super::testing::MemSystem::default();
        let package = package_with_dll_action(super::super::testing::PRODUCT, Vec::new());
        let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &super::super::testing::system(), &[]);
        // Up to its DLL action, after CostFinalize.
        session.begin();
        assert!(matches!(session.step(&mut sys), Step::Custom { ref action, .. } if action == "ServerAction"));
        let ctx = ApiContext::default();
        let handle = new_handle(&ctx, Handle::Session(Rc::new(RefCell::new(session))));
        let mut m = Sparse::new(4);
        assert_eq!(ask_tables(&ctx, &mut m, handle), TABLE_ANSWERS);
        // A feature set absent on a product not installed: its components
        // have nothing to do (LibreOffice's SelectLanguage sets the
        // language packs it does not want absent); set local again, they
        // are installed.
        let states = |m: &mut Sparse, api: &str, name: &str| {
            unicode::write_wide(m, 0x100, &name.encode_utf16().collect::<Vec<_>>(), true);
            let code = dispatch(&ctx, m, api, &[handle, 0x100, 0x200, 0x204]).unwrap().value;
            (code, m.read_u32(0x200).unwrap() as i32, m.read_u32(0x204).unwrap() as i32)
        };
        unicode::write_wide(&mut m, 0x300, &"Main".encode_utf16().collect::<Vec<_>>(), true);
        assert_eq!(dispatch(&ctx, &mut m, "MsiSetFeatureStateW", &[handle, 0x300, 2]).unwrap().value, 0);
        assert_eq!(states(&mut m, "MsiGetFeatureStateW", "Main"), (0, 2, 2));
        assert_eq!(states(&mut m, "MsiGetComponentStateW", "Runtime"), (0, 2, -1));
        assert_eq!(dispatch(&ctx, &mut m, "MsiSetFeatureStateW", &[handle, 0x300, 3]).unwrap().value, 0);
        assert_eq!(states(&mut m, "MsiGetComponentStateW", "Runtime"), (0, 2, 3));
        // No session: no database.
        assert_eq!(dispatch(&ctx, &mut m, "MsiGetActiveDatabase", &[0x1234]).unwrap().value, 0);
        assert_eq!(arg_count("MsiGetActiveDatabase"), Some(1), "it takes the session");
        for (ordinal, name) in [(31, "MsiDatabaseOpenViewA"), (58, "MsiGetFeatureStateW"), (159, "MsiViewExecute"), (160, "MsiViewFetch")] {
            assert_eq!(ordinal_name("msi.dll", ordinal), Some(name));
            assert!(arg_count(name).is_some(), "{name}");
        }
    }

    #[test]
    fn messages_reach_handlers_as_windows_words_them() {
        let (kind, text, fields) = message_parts(&Message::ActionStart("InstallFiles".into(), "Copying new files".into()), [2026, 1, 1, 9, 5, 7]);
        assert_eq!((kind, text.as_str()), (MESSAGE_ACTIONSTART, "Action 09:05:07: InstallFiles. Copying new files"));
        assert_eq!(fields[1], Field::Str("InstallFiles".into()));
        let (kind, text, fields) = message_parts(&Message::Progress([0, 1000, 0, 0]), [0; 6]);
        assert_eq!((kind, text.as_str()), (MESSAGE_PROGRESS, "1: 0 2: 1000 3: 0 4: 0 "));
        assert_eq!(fields[2], Field::Int(1000));
    }
}

#[cfg(test)]
mod arg_count_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod ui_high_tests;
