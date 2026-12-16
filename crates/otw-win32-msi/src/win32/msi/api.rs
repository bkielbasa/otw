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
//!   `MsiEvaluateCondition`, `MsiGetLanguage`.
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
};
use crate::{
    kernel::pe::ImportName,
    win32::{jobs, jobs::Action, unicode, ApiContext, ApiOutcome, GuestMemory},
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
        16 => "MsiConfigureProductW",
        17 => "MsiCreateRecord",
        34 => "MsiDoActionW",
        44 => "MsiEnumProductsA",
        45 => "MsiEnumProductsW",
        47 => "MsiEvaluateConditionW",
        49 => "MsiGetActiveDatabase",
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
        115 => "MsiRecordGetFieldCount",
        116 => "MsiRecordGetInteger",
        117 => "MsiRecordGetStringA",
        118 => "MsiRecordGetStringW",
        119 => "MsiRecordIsNull",
        121 => "MsiRecordSetInteger",
        124 => "MsiRecordSetStringA",
        125 => "MsiRecordSetStringW",
        136 => "MsiSetExternalUIA",
        137 => "MsiSetExternalUIW",
        141 => "MsiSetInternalUI",
        143 => "MsiSetMode",
        144 => "MsiSetPropertyA",
        145 => "MsiSetPropertyW",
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
        "MsiCloseAllHandles" | "MsiGetActiveDatabase" | "MsiGetLanguage" => 0,
        "MsiCloseHandle" | "MsiCreateRecord" | "MsiRecordGetFieldCount" | "MsiRecordClearData" | "MsiQueryProductStateW"
        | "MsiQueryProductStateA" => 1,
        "MsiRecordGetInteger" | "MsiRecordIsNull" | "MsiSetInternalUI" | "MsiEnumProductsW" | "MsiEnumProductsA"
        | "MsiGetMode" | "MsiInstallProductW" | "MsiInstallProductA" | "MsiQueryFeatureStateW" | "MsiEvaluateConditionW"
        | "MsiDoActionW" | "MsiGetProductCodeW" => 2,
        "MsiRecordSetInteger" | "MsiRecordSetStringW" | "MsiRecordSetStringA" | "MsiSetExternalUIW" | "MsiSetExternalUIA"
        | "MsiEnableLogW" | "MsiEnableLogA" | "MsiLocateComponentW" | "MsiSetPropertyW" | "MsiSetPropertyA"
        | "MsiConfigureProductW" | "MsiProcessMessage" | "MsiSetMode" => 3,
        "MsiRecordGetStringW" | "MsiRecordGetStringA" | "MsiFormatRecordW" | "MsiFormatRecordA" | "MsiSetExternalUIRecord"
        | "MsiGetProductInfoW" | "MsiGetProductInfoA" | "MsiEnumRelatedProductsW" | "MsiEnumRelatedProductsA"
        | "MsiGetComponentPathW" | "MsiRemovePatchesW" | "MsiConfigureProductExW" | "MsiGetPropertyW" | "MsiGetPropertyA"
        | "MsiGetTargetPathW" | "MsiGetSourcePathW" => 4,
        "MsiDeterminePatchSequenceW" => 5,
        "MsiGetProductInfoExW" | "MsiGetPatchInfoExW" | "MsiDetermineApplicablePatchesW" => 6,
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
}

/// The program's external user interface handler.
#[derive(Clone, Copy, Debug, Default)]
struct External {
    handler: u32,
    filter: u32,
    context: u32,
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

fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr(memory, va))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr(memory, va)).into_owned()
    }
}

/// Write a string to (buffer, &length in characters) as MSI does: the
/// length without the terminator; ERROR_MORE_DATA (and the length needed)
/// when it does not fit.
fn give_text(memory: &mut dyn GuestMemory, text: &str, buffer: u32, length: u32, wide: bool) -> u32 {
    let units: Vec<u16> = if wide { text.encode_utf16().collect() } else { text.bytes().map(u16::from).collect() };
    if length == 0 {
        return if buffer == 0 { ERROR_SUCCESS } else { ERROR_INVALID_PARAMETER };
    }
    let room = memory.read_u32(length).unwrap_or(0) as usize;
    let _ = memory.write_u32(length, units.len() as u32);
    if buffer == 0 {
        return ERROR_SUCCESS;
    }
    if room <= units.len() {
        if room > 0 {
            let cut = &units[..room - 1];
            if wide {
                unicode::write_wide(memory, buffer, cut, true);
            } else {
                let mut bytes: Vec<u8> = cut.iter().map(|&u| u as u8).collect();
                bytes.push(0);
                let _ = memory.write_bytes(buffer, &bytes);
            }
        }
        return ERROR_MORE_DATA;
    }
    if wide {
        unicode::write_wide(memory, buffer, &units, true);
    } else {
        let mut bytes = unicode::wide_to_ansi(&units);
        bytes.push(0);
        let _ = memory.write_bytes(buffer, &bytes);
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
        crate::win32::crt::resolve_unredirected(self.ctx, &unicode::wide_to_ansi(&path.encode_utf16().collect::<Vec<_>>()), op).ok()
    }
}

fn to_registry(kind: u32, data: &[u8]) -> Vec<u8> {
    match kind {
        engine::REG_SZ | engine::REG_EXPAND_SZ | engine::REG_MULTI_SZ => unicode::wide_to_ansi(&String::from_utf8_lossy(data).encode_utf16().collect::<Vec<_>>()),
        _ => data.to_vec(),
    }
}

fn from_registry(kind: u32, data: Vec<u8>) -> Vec<u8> {
    match kind {
        engine::REG_SZ | engine::REG_EXPAND_SZ | engine::REG_MULTI_SZ => {
            String::from_utf16_lossy(&unicode::ansi_to_wide(&data)).into_bytes()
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
        std::fs::write(&host, data).map_err(|_| 5u32)
    }
    fn delete(&mut self, path: &str) -> bool {
        self.host(path, crate::win32::security::FileOp::Write).is_some_and(|h| std::fs::remove_file(h).is_ok())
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
    fn shortcut(&mut self, link: &str, target: &str, arguments: &str, description: &str, directory: &str) -> Result<(), u32> {
        let bytes = crate::win32::lnk::write(&crate::win32::lnk::ShellLink {
            target: target.into(),
            arguments: arguments.into(),
            working_dir: directory.into(),
            description: description.into(),
            ..Default::default()
        });
        self.write(link, &bytes)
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
                return Action::Call(external.handler, vec![external.context, kind, argument]);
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
                let module = crate::win32::module::load_library(ctx, memory, &path, 0).map_err(|_| None)?;
                let entry = crate::win32::module::proc_address(ctx, memory, module, &ImportName::ByName(target.into()), 0).ok_or(None)?;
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
        let window = crate::win32::controls::ProgressWindow::open(ctx, memory, session.prop("ProductName").as_bytes(), text.as_bytes())?;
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
        self.cancelled |= self.window.update(ctx, memory, detail.as_bytes(), permille);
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
    fn shortcut(&mut self, link: &str, target: &str, arguments: &str, description: &str, directory: &str) -> Result<(), u32> {
        self.sys.shortcut(link, target, arguments, description, directory)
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

/// A job function's job, started on its arguments.
pub fn start(ctx: &ApiContext, memory: &mut dyn GuestMemory, api: &str, args: &[u32]) -> (Option<jobs::Job>, Action) {
    let started = match api {
        "MsiInstallProductW" => {
            let (path, command) = (read_text(memory, args[0], true), read_text(memory, args[1], true));
            install(ctx, &path, &command)
        }
        "MsiConfigureProductExW" => {
            let (code, command) = (read_text(memory, args[0], true), read_text(memory, args[3], true));
            configure(ctx, &code, args[2], &command)
        }
        "MsiConfigureProductW" => configure(ctx, &read_text(memory, args[0], true), args[2], ""),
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

fn session_of(ctx: &ApiContext, handle: u32) -> Option<Rc<RefCell<Session>>> {
    match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&handle) {
        Some(Handle::Session(session)) => Some(session.clone()),
        _ => None,
    }
}

fn field_text(field: &Field) -> String {
    match field {
        Field::Null => String::new(),
        Field::Int(v) => v.to_string(),
        Field::Str(s) => s.clone(),
    }
}

/// MsiFormatRecord: field 0 formatted with the record's fields (and the
/// session's properties, with a session).
fn format_record(ctx: &ApiContext, session: u32, record: u32) -> Option<String> {
    let fields = match ctx.shared.borrow().ext.get::<MsiState>().handles.get(&record) {
        Some(Handle::Record(fields)) => fields.clone(),
        _ => return None,
    };
    let template = fields.first().map(field_text).unwrap_or_default();
    let session = session_of(ctx, session);
    let template = if template.is_empty() {
        (1..fields.len()).map(|i| format!("{i}: [{i}] ")).collect()
    } else {
        template
    };
    Some(super::format::format(&template, &|name: &str| {
        if let Ok(index) = name.parse::<usize>() {
            return fields.get(index).map(field_text);
        }
        session.as_ref().and_then(|s| s.borrow().format(&format!("[{name}]")).into())
    }))
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    let wide = !name.ends_with('A');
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
            ctx.shared.borrow_mut().ext.get_mut::<MsiState>().handles.retain(|_, h| matches!(h, Handle::Session(_)));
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
        "MsiRecordIsNull" => u32::from(matches!(record_field(ctx, args[0], args[1]), Some(Field::Null) | None)),
        "MsiRecordGetStringW" | "MsiRecordGetStringA" => match record_field(ctx, args[0], args[1]) {
            Some(field) => give_text(memory, &field_text(&field), args[2], args[3], wide),
            None => ERROR_INVALID_HANDLE,
        },
        "MsiRecordSetStringW" | "MsiRecordSetStringA" | "MsiRecordSetInteger" => {
            let value = match name {
                "MsiRecordSetInteger" => Field::Int(args[2] as i32),
                _ => match read_text(memory, args[2], wide) {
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
            Some(text) => give_text(memory, &text, args[2], args[3], wide),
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
        // (handler, filter, context): the previous handler.
        "MsiSetExternalUIW" | "MsiSetExternalUIA" => {
            let mut shared = ctx.shared.borrow_mut();
            let previous = shared.ext.get_mut::<MsiState>().external.filter(|e| !e.record).map_or(0, |e| e.handler);
            shared.ext.get_mut::<MsiState>().external = (args[0] != 0).then_some(External { handler: args[0], filter: args[1], context: args[2], record: false });
            previous
        }
        // (handler, filter, context, &previous)
        "MsiSetExternalUIRecord" => {
            let mut shared = ctx.shared.borrow_mut();
            let previous = shared.ext.get_mut::<MsiState>().external.filter(|e| e.record).map_or(0, |e| e.handler);
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], previous);
            }
            shared.ext.get_mut::<MsiState>().external = (args[0] != 0).then_some(External { handler: args[0], filter: args[1], context: args[2], record: true });
            ERROR_SUCCESS
        }
        // (mode, file, attributes)
        "MsiEnableLogW" | "MsiEnableLogA" => {
            let path = read_text(memory, args[1], wide);
            ctx.shared.borrow_mut().ext.get_mut::<MsiState>().log = (args[0] != 0 && !path.is_empty()).then_some(path);
            ERROR_SUCCESS
        }
        // ── Installing ──
        "MsiInstallProductW" | "MsiConfigureProductExW" | "MsiConfigureProductW" => jobs::call_directly(ctx, memory, name, args),
        "MsiInstallProductA" => {
            let (path, command) = (read_text(memory, args[0], false), read_text(memory, args[1], false));
            install_package(ctx, memory, &path, &command, None)
        }
        // ── What is installed ──
        "MsiQueryProductStateW" | "MsiQueryProductStateA" => {
            let code = read_text(memory, args[0], wide);
            if products::is_installed(&mut sys, &code) { INSTALLSTATE_DEFAULT } else { INSTALLSTATE_UNKNOWN }
        }
        // (product, property, buffer, &length)
        "MsiGetProductInfoW" | "MsiGetProductInfoA" => {
            let (code, property) = (read_text(memory, args[0], wide), read_text(memory, args[1], wide));
            if !products::is_installed(&mut sys, &code) {
                ERROR_UNKNOWN_PRODUCT
            } else {
                match products::info(&mut sys, &code, &property) {
                    Some(value) => give_text(memory, &value, args[2], args[3], wide),
                    None => ERROR_UNKNOWN_PROPERTY,
                }
            }
        }
        // (product, user SID, context, property, buffer, &length)
        "MsiGetProductInfoExW" => {
            let (code, property) = (read_text(memory, args[0], true), read_text(memory, args[3], true));
            if !products::is_installed(&mut sys, &code) {
                ERROR_UNKNOWN_PRODUCT
            } else {
                match products::info(&mut sys, &code, &property) {
                    Some(value) => give_text(memory, &value, args[4], args[5], true),
                    None => ERROR_UNKNOWN_PROPERTY,
                }
            }
        }
        // (upgrade code, reserved, index, buffer of 39)
        "MsiEnumRelatedProductsW" | "MsiEnumRelatedProductsA" => {
            let upgrade = read_text(memory, args[0], wide);
            match products::related(&mut sys, &upgrade).get(args[2] as usize) {
                Some(code) => {
                    let _ = memory.write_u32(0, 0);
                    write_guid(memory, code, args[3], wide);
                    ERROR_SUCCESS
                }
                None => ERROR_NO_MORE_ITEMS,
            }
        }
        // (index, buffer of 39)
        "MsiEnumProductsW" | "MsiEnumProductsA" => match products::all(&mut sys).get(args[0] as usize) {
            Some(code) => {
                write_guid(memory, code, args[1], wide);
                ERROR_SUCCESS
            }
            None => ERROR_NO_MORE_ITEMS,
        },
        // (product, user SID, contexts, index, buffer, &context, SID, &SID length)
        "MsiEnumProductsExW" => {
            let wanted = read_text(memory, args[0], true);
            let all = products::all(&mut sys);
            let list: Vec<String> = all.into_iter().filter(|c| wanted.is_empty() || c.eq_ignore_ascii_case(&wanted)).collect();
            match list.get(args[3] as usize) {
                Some(code) => {
                    if args[4] != 0 {
                        write_guid(memory, code, args[4], true);
                    }
                    if args[5] != 0 {
                        // MSIINSTALLCONTEXT_MACHINE (4) or USERUNMANAGED (2).
                        let machine = products::per_machine(&mut sys, code);
                        let _ = memory.write_u32(args[5], if machine { 4 } else { 2 });
                    }
                    if args[7] != 0 {
                        let _ = memory.write_u32(args[7], 0);
                    }
                    ERROR_SUCCESS
                }
                None => ERROR_NO_MORE_ITEMS,
            }
        }
        // (product, component, buffer, &length): an install state.
        "MsiGetComponentPathW" => {
            let (code, component) = (read_text(memory, args[0], true), read_text(memory, args[1], true));
            match products::component(&mut sys, &component, Some(&code)) {
                Some((_, path)) => {
                    let _ = give_text(memory, &path, args[2], args[3], true);
                    if path.is_empty() || sys.exists(&path) || path.starts_with(|c: char| c.is_ascii_digit()) { INSTALLSTATE_LOCAL } else { INSTALLSTATE_ABSENT }
                }
                None => INSTALLSTATE_UNKNOWN,
            }
        }
        // (component, buffer, &length)
        "MsiLocateComponentW" => {
            let component = read_text(memory, args[0], true);
            match products::component(&mut sys, &component, None) {
                Some((_, path)) => {
                    let _ = give_text(memory, &path, args[1], args[2], true);
                    INSTALLSTATE_LOCAL
                }
                None => INSTALLSTATE_UNKNOWN,
            }
        }
        // (product, feature)
        "MsiQueryFeatureStateW" => {
            let (code, feature) = (read_text(memory, args[0], true), read_text(memory, args[1], true));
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
        "MsiGetPropertyW" | "MsiGetPropertyA" => match session_of(ctx, args[0]) {
            Some(session) => {
                let value = session.borrow().prop(&read_text(memory, args[1], wide));
                give_text(memory, &value, args[2], args[3], wide)
            }
            None => ERROR_INVALID_HANDLE,
        },
        "MsiSetPropertyW" | "MsiSetPropertyA" => match session_of(ctx, args[0]) {
            Some(session) => {
                let (property, value) = (read_text(memory, args[1], wide), read_text(memory, args[2], wide));
                session.borrow_mut().set_prop(&property, &value);
                ERROR_SUCCESS
            }
            None => ERROR_INVALID_HANDLE,
        },
        // (session, mode): MSIRUNMODE_SCHEDULED (16) and the like are off.
        "MsiGetMode" => match (session_of(ctx, args[0]), args[1]) {
            (Some(session), 3) => u32::from(session.borrow().removing()),
            _ => 0,
        },
        "MsiSetMode" => ERROR_SUCCESS,
        "MsiGetLanguage" => 1033,
        "MsiGetActiveDatabase" => 0,
        "MsiDoActionW" => ERROR_SUCCESS,
        // (session, folder, buffer, &length)
        "MsiGetTargetPathW" | "MsiGetSourcePathW" => match session_of(ctx, args[0]) {
            Some(session) => {
                let folder = read_text(memory, args[1], true);
                let path = session.borrow().dirs.get(&folder).cloned().or_else(|| Some(session.borrow().prop(&folder))).unwrap_or_default();
                give_text(memory, &path, args[2], args[3], true)
            }
            None => ERROR_INVALID_HANDLE,
        },
        "MsiEvaluateConditionW" => match session_of(ctx, args[0]) {
            Some(session) => {
                let text = read_text(memory, args[1], true);
                let lookup = |r: super::cond::Ref<'_>| match r {
                    super::cond::Ref::Property(name) => session.borrow().prop(name),
                    _ => String::new(),
                };
                match super::cond::evaluate(&text, &lookup) {
                    Some(true) => 1,
                    Some(false) => 0,
                    None => 3, // MSICONDITION_ERROR
                }
            }
            None => 3,
        },
        // (session, type, record): to the log; errors return IDOK.
        "MsiProcessMessage" => {
            let text = format_record(ctx, args[0], args[2]).unwrap_or_default();
            if let Some(session) = session_of(ctx, args[0]) {
                session.borrow_mut().log.push(text);
            }
            if args[1] & 0xFF00_0000 == MESSAGE_ERROR { 1 } else { 0 }
        }
        "MsiGetProductCodeW" => {
            let component = read_text(memory, args[0], true);
            match products::component(&mut sys, &component, None) {
                Some((code, _)) => {
                    write_guid(memory, &code, args[1], true);
                    ERROR_SUCCESS
                }
                None => ERROR_UNKNOWN_COMPONENT,
            }
        }
        _ => {
            let _ = (ERROR_FILE_NOT_FOUND, ERROR_UNKNOWN_FEATURE);
            return None;
        }
    };
    ok(value)
}

fn write_guid(memory: &mut dyn GuestMemory, code: &str, buffer: u32, wide: bool) {
    if wide {
        let units: Vec<u16> = code.encode_utf16().collect();
        unicode::write_wide(memory, buffer, &units, true);
    } else {
        let mut bytes = code.as_bytes().to_vec();
        bytes.push(0);
        let _ = memory.write_bytes(buffer, &bytes);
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
