//! Installing a package: a session over its database runs the install
//! sequence (`InstallExecuteSequence`) action by action, as Windows
//! Installer does.
//!
//! - Properties: the system's (folders, Windows version, the user), the
//!   package's `Property` table, then the command line's.
//! - CostFinalize resolves the `Directory` tree (a directory named after a
//!   set property is that folder: `System64Folder`, `INSTALLDIR=...`) and
//!   decides each feature (its level against INSTALLLEVEL, `Condition`
//!   rows, `ADDLOCAL`, `REMOVE`) and component (in a chosen feature, its
//!   `Condition`).
//! - The standard actions: AppSearch (`RegLocator`, `CompLocator`,
//!   `IniLocator`, `DrLocator`, `Signature`: `search`), LaunchConditions,
//!   FindRelatedProducts and RemoveExistingProducts (`Upgrade`),
//!   CreateFolders, InstallFiles (from the package's cabinets, embedded
//!   `#name` or beside it, or its source tree), RemoveFiles,
//!   DuplicateFiles, MoveFiles, RemoveDuplicateFiles and Register/
//!   UnregisterFonts (`moves`), WriteRegistryValues and
//!   RemoveRegistryValues, WriteIniValues and RemoveIniValues (`ini`),
//!   SelfRegModules and SelfUnregModules (`selfreg`), InstallServices,
//!   StartServices, StopServices and DeleteServices (`services`),
//!   CreateShortcuts, WriteEnvironmentStrings, RegisterProduct /
//!   PublishProduct (the product in the installer's registry, `products`),
//!   InstallFinalize; the rest have nothing to do here.
//! - Custom actions: setting a property (51) or a directory (35), an error
//!   (19); DLL and program actions (1, 2, 17, 18, 34, 50) are handed to the
//!   caller ([`Step::Custom`]), which runs them in the program's process.
//!   One in the script (`msidbCustomActionTypeInScript`, #673) runs as
//!   Windows Installer runs it from its script: a deferred one where it
//!   is in the sequence, a commit one when InstallFinalize ends the
//!   script, a rollback one only if the install fails; each sees only
//!   [`InScript`]'s context (its `CustomActionData`, `ProductCode`,
//!   `UserSID`).
//! - Each change is remembered so a failure undoes the install (files
//!   restored, values put back).
//!
//! What it touches goes through [`System`]: OTW's drive and registry for a
//! real install, memory for the tests.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

use super::{
    cond::{self, Ref},
    db::Database,
    format, products,
};
use crate::win32::cab::{CabError, CabSet};

mod ini;
mod moves;
mod search;
mod selfreg;
mod services;

pub use services::{ServiceControl, SERVICES};

pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;
pub const REG_MULTI_SZ: u32 = 7;

pub const ERROR_SUCCESS: u32 = 0;
pub const ERROR_INSTALL_USEREXIT: u32 = 1602;
pub const ERROR_INSTALL_FAILURE: u32 = 1603;
pub const ERROR_INSTALL_SOURCE_ABSENT: u32 = 1612;
pub const ERROR_SUCCESS_REBOOT_REQUIRED: u32 = 3010;

/// Where an install's changes go.
pub trait System {
    fn read(&mut self, path: &str) -> Option<Vec<u8>>;
    /// Write a file, making its folder.
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), u32>;
    fn delete(&mut self, path: &str) -> bool;
    fn create_dir(&mut self, path: &str) -> Result<(), u32>;
    /// Remove a folder if it is empty.
    fn remove_dir(&mut self, path: &str) -> bool;
    fn exists(&mut self, path: &str) -> bool;
    /// A file's names in a folder matching a wildcard pattern.
    fn list(&mut self, dir: &str, pattern: &str) -> Vec<String>;
    /// Registry keys are full paths (`HKEY_LOCAL_MACHINE\...`); strings
    /// are UTF-8 here.
    fn reg_get(&mut self, key: &str, name: &str) -> Option<(u32, Vec<u8>)>;
    fn reg_set(&mut self, key: &str, name: &str, kind: u32, data: &[u8]);
    fn reg_create(&mut self, key: &str);
    fn reg_delete_value(&mut self, key: &str, name: &str);
    fn reg_delete_tree(&mut self, key: &str);
    fn reg_subkeys(&mut self, key: &str) -> Vec<String>;
    fn reg_value_names(&mut self, key: &str) -> Vec<String>;
    fn env(&mut self, name: &str) -> Option<String>;
    fn set_env(&mut self, name: &str, value: Option<&str>);
    /// Make a shortcut (`.lnk`) at `path`.
    fn shortcut(&mut self, path: &str, link: &Link) -> Result<(), u32>;
    /// Local time: year, month, day, hour, minute, second.
    fn now(&mut self) -> [u16; 6];
    /// The bytes free on the volume holding `path` and the bytes of its
    /// clusters (what a file takes at the least), if it says.
    fn free_space(&mut self, _path: &str) -> Option<(u64, u32)> {
        None
    }
    /// A moment in a long step (a cabinet's block unpacked, a file
    /// written) where the system may do other work: let the desktop
    /// look at the program, bring a progress window up to date.
    fn breathe(&mut self) {}
    /// Set a file's attributes (FILE_ATTRIBUTE_* read-only, hidden,
    /// system), as the File table's msidbFileAttributes ask (#773).
    fn set_attributes(&mut self, _path: &str, _attributes: u32) {}
    /// The names of a folder's subfolders (AppSearch's DrLocator searches
    /// below a folder, #38).
    fn list_dirs(&mut self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    /// The service control manager (StartServices, StopServices,
    /// DeleteServices, #38): Err with the Win32 error.
    fn control_service(&mut self, _name: &str, _control: &ServiceControl) -> Result<(), u32> {
        Err(services::ERROR_CALL_NOT_IMPLEMENTED)
    }
    /// The registry string of a key's value, if it is one.
    fn reg_string(&mut self, key: &str, name: &str) -> Option<String> {
        let (kind, data) = self.reg_get(key, name)?;
        match kind {
            REG_SZ | REG_EXPAND_SZ | REG_MULTI_SZ => Some(String::from_utf8_lossy(&data).trim_end_matches('\0').into()),
            REG_DWORD if data.len() >= 4 => Some(format!("#{}", u32::from_le_bytes([data[0], data[1], data[2], data[3]]))),
            _ => Some(data.iter().map(|b| format!("{b:02X}")).collect()),
        }
    }
}

/// A shortcut of the `Shortcut` table, as CreateShortcuts makes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub target: String,
    pub arguments: String,
    pub description: String,
    /// The working folder.
    pub directory: String,
    /// The file its icon is in (an `Icon` table icon, copied out), empty
    /// for its target's; with `icon_index`, which of its icons.
    pub icon: String,
    pub icon_index: i32,
    /// ShowCmd: SW_SHOWNORMAL (1), SW_SHOWMAXIMIZED (3) or
    /// SW_SHOWMINNOACTIVE (7); 0 when the row has none.
    pub show: u32,
}

/// A message for the program's user interface (INSTALLMESSAGE_*).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// INSTALLMESSAGE_ACTIONSTART: the action, its description.
    ActionStart(String, String),
    /// INSTALLMESSAGE_ACTIONDATA: what the action is doing (a file).
    ActionData(String),
    /// INSTALLMESSAGE_PROGRESS: fields 1-4.
    Progress([i32; 4]),
    /// INSTALLMESSAGE_INFO: a log line.
    Info(String),
    /// INSTALLMESSAGE_ERROR (or USER for type 19 actions): its text.
    Error(String),
}

/// What the caller is to do after an action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Go on with the next action.
    Next,
    /// Run a custom action in the program's process: its type, its source
    /// (a `Binary` stream's name, a file's path, a directory) and target
    /// (an entry point, a command line).
    Custom { action: String, kind: u32, source: String, target: String },
    /// The sequence is over (or stopped): the result to return.
    Done(u32),
}

/// When a custom action runs, from its type's execution flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Execution {
    /// Where it is in the sequence, with the session's properties.
    Immediate,
    /// In the script (msidbCustomActionTypeInScript, 0x400).
    Deferred,
    /// In the rollback script (and msidbCustomActionTypeRollback, 0x100):
    /// only if the install fails.
    Rollback,
    /// When the script is done (and msidbCustomActionTypeCommit, 0x200).
    Commit,
}

impl Execution {
    pub fn of(kind: u32) -> Self {
        match (kind & 0x400 != 0, kind & 0x100 != 0, kind & 0x200 != 0) {
            (false, ..) => Execution::Immediate,
            (true, true, _) => Execution::Rollback,
            (true, false, true) => Execution::Commit,
            (true, false, false) => Execution::Deferred,
        }
    }
}

/// What a custom action run from the script knows of the install: a
/// script holds no properties, only what was written in it when the
/// action was scheduled (#673).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InScript {
    pub action: String,
    pub execution: Execution,
    /// `CustomActionData`: the value of the property named after the
    /// action when it was scheduled.
    pub data: String,
    pub product_code: String,
    pub user_sid: String,
}

/// What an action is to do to a component.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Nothing,
    Local,
    Absent,
}

#[derive(Clone, Debug)]
pub struct ComponentState {
    pub id: String,
    pub directory: String,
    pub attributes: i32,
    pub key_path: String,
    pub request: Request,
    pub installed: bool,
}

#[derive(Clone, Debug)]
pub struct FeatureState {
    pub parent: String,
    pub level: i32,
    pub request: Request,
    pub installed: bool,
}

/// Where a file to install comes from.
#[derive(Clone, Debug)]
enum Source {
    /// A cabinet's folder, at `offset` in its unpacked data.
    Cabinet { cabinet: String, folder: usize, offset: u32, length: u32 },
    /// A file beside the package (its source tree).
    Loose(String),
}

/// msidbFileAttributesReadOnly, msidbFileAttributesHidden and
/// msidbFileAttributesSystem: FILE_ATTRIBUTE_READONLY, _HIDDEN, _SYSTEM.
const FILE_ATTRIBUTES: u32 = 0x7;

/// A file InstallFiles copies: to `dir` as `name`.
#[derive(Clone, Debug)]
struct FileCopy {
    dir: String,
    name: String,
    size: i32,
    /// The File table's Attributes (msidbFileAttributes*).
    attributes: i32,
    version: String,
    source: Source,
}

/// The files of one cabinet folder, filled from its unpacked data as it
/// comes: only the files being filled are held.
struct Feed<'a> {
    group: &'a [FileCopy],
    /// The files by where they start in the folder.
    order: Vec<usize>,
    /// The next file of `order` not started yet.
    next: usize,
    /// The files started: their bytes so far.
    active: Vec<(usize, Vec<u8>)>,
    done: usize,
    failure: Option<u32>,
    /// Where the next chunk starts in the folder.
    position: u64,
}

impl<'a> Feed<'a> {
    fn new(group: &'a [FileCopy]) -> Self {
        let mut order: Vec<usize> = (0..group.len()).collect();
        order.sort_by_key(|&n| Self::range(&group[n]).0);
        Feed { group, order, next: 0, active: Vec::new(), done: 0, failure: None, position: 0 }
    }

    fn range(copy: &FileCopy) -> (u64, u64) {
        match copy.source {
            Source::Cabinet { offset, length, .. } => (offset as u64, offset as u64 + length as u64),
            Source::Loose(_) => (0, 0),
        }
    }

    /// The folder's next `chunk`: the files it completes are written.
    /// Whether more is wanted.
    fn deliver(&mut self, session: &mut Session, sys: &mut dyn System, chunk: &[u8]) -> bool {
        let end = self.position + chunk.len() as u64;
        // Files that start by the chunk's end: an empty one is complete.
        while self.next < self.order.len() && Self::range(&self.group[self.order[self.next]]).0 <= end {
            let n = self.order[self.next];
            let (start, stop) = Self::range(&self.group[n]);
            self.next += 1;
            if start == stop {
                if let Err(code) = session.place(sys, &self.group[n], &[]) {
                    self.failure = Some(code);
                    return false;
                }
                self.done += 1;
                continue;
            }
            // The size is the cabinet's word: grown as the bytes come.
            self.active.push((n, Vec::with_capacity((stop - start).min(1 << 20) as usize)));
        }
        let mut k = 0;
        while k < self.active.len() {
            let n = self.active[k].0;
            let (start, stop) = Self::range(&self.group[n]);
            let (from, to) = (start.max(self.position), stop.min(end));
            if from < to {
                self.active[k].1.extend_from_slice(&chunk[(from - self.position) as usize..(to - self.position) as usize]);
            }
            if self.active[k].1.len() as u64 == stop - start {
                let (_, data) = self.active.swap_remove(k);
                if let Err(code) = session.place(sys, &self.group[n], &data) {
                    self.failure = Some(code);
                    return false;
                }
                self.done += 1;
            } else {
                k += 1;
            }
        }
        self.position = end;
        self.done < self.group.len()
    }
}

/// A change to undo if the install fails.
#[derive(Clone, Debug)]
enum Undo {
    /// A file written: its earlier contents, if it had any.
    File(String, Option<Vec<u8>>),
    Dir(String),
    /// A value set or removed: its earlier type and data.
    Value(String, String, Option<(u32, Vec<u8>)>),
    Key(String),
    /// A service started or stopped: what puts it back.
    Service(String, ServiceControl),
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Session({})", self.prop("ProductCode"))
    }
}

pub struct Session {
    pub db: Rc<Database>,
    pub props: BTreeMap<String, String>,
    /// Target folders by directory key (with a trailing backslash).
    pub dirs: HashMap<String, String>,
    source_dirs: HashMap<String, String>,
    pub components: BTreeMap<String, ComponentState>,
    pub features: BTreeMap<String, FeatureState>,
    pub messages: Vec<Message>,
    pub log: Vec<String>,
    undo: Vec<Undo>,
    /// The File table by key: its component and long name.
    files: core::cell::OnceCell<HashMap<String, (String, String)>>,
    /// The actions left to run, in order.
    queue: Vec<(String, String)>,
    result: u32,
    reboot: bool,
    /// The custom action from the script running now, if one is.
    pub running: Option<InScript>,
    /// Rollback and commit custom actions scheduled, for when the
    /// install fails or ends.
    rollbacks: Vec<(Step, InScript)>,
    commits: Vec<(Step, InScript)>,
    /// Those to run now, before the rest of the sequence.
    due: std::collections::VecDeque<(Step, InScript)>,
    /// The install failed and its rollback actions are running.
    rolling_back: bool,
}

/// Split `short|long` and take the long name.
fn long_name(name: &str) -> &str {
    name.rsplit('|').next().unwrap_or(name)
}

fn with_slash(path: &str) -> String {
    if path.ends_with('\\') {
        path.into()
    } else {
        format!("{path}\\")
    }
}

/// A version `1.2.3.4` as numbers (missing parts 0).
pub fn version(text: &str) -> [u32; 4] {
    let mut out = [0; 4];
    for (i, part) in text.trim().trim_start_matches(['v', 'V']).split('.').take(4).enumerate() {
        out[i] = part.trim().parse().unwrap_or(0);
    }
    out
}

/// A product version packed as Windows Installer stores it.
pub fn packed_version(text: &str) -> u32 {
    let [a, b, c, _] = version(text);
    (a & 0xFF) << 24 | (b & 0xFF) << 16 | (c & 0xFFFF)
}

/// Whether a file name matches a pattern of `*` and `?`, ignoring case.
pub fn wildcard(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    go(&pattern.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>())
}

impl Session {
    /// A session for the package at `package` (a guest path), with the
    /// system's properties `system` and the command line's `command`.
    pub fn new(db: Database, package: &str, system: &[(String, String)], command: &[(String, String)]) -> Self {
        let mut props = BTreeMap::new();
        for (name, value) in system {
            props.insert(name.clone(), value.clone());
        }
        for record in db.records("Property") {
            props.insert(record.str("Property").into(), record.str("Value").into());
        }
        let source = package.rsplit_once('\\').map(|(d, _)| format!("{d}\\")).unwrap_or_default();
        props.insert("OriginalDatabase".into(), package.into());
        props.insert("DATABASE".into(), package.into());
        props.insert("SourceDir".into(), source.clone());
        props.insert("SOURCEDIR".into(), source);
        let platform = db.summary.platform().to_ascii_lowercase();
        if platform.contains("x64") || platform.contains("amd64") || platform.contains("arm64") {
            props.insert("Msix64".into(), props.get("VersionNT64").cloned().unwrap_or_default());
        }
        for (name, value) in command {
            props.insert(name.clone(), value.clone());
        }
        Session {
            db: Rc::new(db),
            props,
            dirs: HashMap::new(),
            source_dirs: HashMap::new(),
            components: BTreeMap::new(),
            features: BTreeMap::new(),
            messages: Vec::new(),
            log: Vec::new(),
            undo: Vec::new(),
            files: core::cell::OnceCell::new(),
            queue: Vec::new(),
            result: ERROR_SUCCESS,
            reboot: false,
            running: None,
            rollbacks: Vec::new(),
            commits: Vec::new(),
            due: std::collections::VecDeque::new(),
            rolling_back: false,
        }
    }

    /// A property as the custom action running sees it: one from the
    /// script only has its context (#673): `CustomActionData`,
    /// `ProductCode` and `UserSID`, as Windows Installer gives deferred
    /// actions; any other property is empty.
    pub fn action_prop(&self, name: &str) -> String {
        match &self.running {
            None => self.prop(name),
            Some(script) => match name {
                "CustomActionData" => script.data.clone(),
                "ProductCode" => script.product_code.clone(),
                "UserSID" => script.user_sid.clone(),
                _ => String::new(),
            },
        }
    }

    /// `MsiGetMode` for the custom action running: MSIRUNMODE_SCHEDULED
    /// (16), _ROLLBACK (17) and _COMMIT (18) by how it runs (#673);
    /// MSIRUNMODE_ROLLBACKENABLED (3) while removing.
    pub fn mode(&self, mode: u32) -> bool {
        let execution = self.running.as_ref().map(|s| s.execution);
        match mode {
            16 => execution == Some(Execution::Deferred),
            17 => execution == Some(Execution::Rollback),
            18 => execution == Some(Execution::Commit),
            3 => self.removing(),
            _ => false,
        }
    }

    pub fn prop(&self, name: &str) -> String {
        self.props.get(name).cloned().unwrap_or_default()
    }

    pub fn set_prop(&mut self, name: &str, value: &str) {
        if value.is_empty() {
            self.props.remove(name);
        } else {
            self.props.insert(name.into(), value.into());
        }
    }

    fn note(&mut self, text: String) {
        if std::env::var_os("OTW_TRACE_MSI").is_some() {
            eprintln!("[msi] {text}");
        }
        self.messages.push(Message::Info(text.clone()));
        self.log.push(text);
    }

    /// Whether everything is being removed (REMOVE=ALL).
    pub fn removing(&self) -> bool {
        self.prop("REMOVE").eq_ignore_ascii_case("ALL")
    }

    /// Per-machine (ALLUSERS=1, or 2 for an administrator).
    pub fn per_machine(&self) -> bool {
        match self.prop("ALLUSERS").as_str() {
            "1" => true,
            "2" => !self.prop("Privileged").is_empty(),
            _ => false,
        }
    }

    pub fn product_code(&self) -> String {
        self.prop("ProductCode")
    }

    /// Expand formatted text.
    pub fn format(&self, text: &str) -> String {
        format::format(text, &|name: &str| self.resolve(name))
    }

    fn resolve(&self, name: &str) -> Option<String> {
        if let Some(file) = name.strip_prefix('#').or_else(|| name.strip_prefix('!')) {
            return self.file_path(file);
        }
        if let Some(component) = name.strip_prefix('$') {
            return self.components.get(component).and_then(|c| self.dirs.get(&c.directory).cloned());
        }
        if let Some(variable) = name.strip_prefix('%') {
            return std::env::var(variable).ok();
        }
        self.props.get(name).cloned().filter(|v| !v.is_empty())
    }

    fn condition(&self, text: &str) -> bool {
        let lookup = |reference: Ref<'_>| -> String {
            match reference {
                Ref::Property(name) => self.prop(name),
                Ref::Environment(name) => std::env::var(name).unwrap_or_default(),
                Ref::ComponentAction(name) => self.components.get(name).map_or(String::new(), |c| request_number(c.request).to_string()),
                Ref::ComponentState(name) => self.components.get(name).map_or(String::new(), |c| if c.installed { "3" } else { "2" }.into()),
                Ref::FeatureAction(name) => self.features.get(name).map_or(String::new(), |f| request_number(f.request).to_string()),
                Ref::FeatureState(name) => self.features.get(name).map_or(String::new(), |f| if f.installed { "3" } else { "2" }.into()),
            }
        };
        cond::evaluate(text, &lookup).unwrap_or(false)
    }

    /// The installed path of a file (by its `File` key).
    pub fn file_path(&self, key: &str) -> Option<String> {
        // The File table by key, made once: LibreOffice's thousands of
        // registry values name files (`[#file]`), each looked up in its
        // 6000 rows before (#482).
        let files = self.files.get_or_init(|| {
            self.db.records("File").iter().map(|r| (r.str("File").to_string(), (r.str("Component_").to_string(), long_name(r.str("FileName")).to_string()))).collect()
        });
        let (component, name) = files.get(key)?;
        let component = self.components.get(component)?;
        let dir = self.dirs.get(&component.directory)?;
        Some(format!("{dir}{name}"))
    }

    /// The actions of a sequence table whose conditions hold, in order.
    fn sequence(&self, table: &str) -> Vec<(String, String)> {
        let mut rows: Vec<(i32, String, String)> = self
            .db
            .records(table)
            .iter()
            .filter_map(|r| {
                let number = r.int("Sequence")?;
                (number > 0).then(|| (number, r.str("Action").to_string(), r.str("Condition").to_string()))
            })
            .collect();
        rows.sort_by_key(|(n, _, _)| *n);
        rows.into_iter().map(|(_, a, c)| (a, c)).collect()
    }

    /// Start the install sequence.
    pub fn begin(&mut self) {
        self.queue = self.sequence("InstallExecuteSequence");
        self.queue.reverse();
        let code = self.product_code();
        self.note(format!("installing {} ({code}) from {}", self.prop("ProductName"), self.prop("OriginalDatabase")));
    }

    /// Run the next action; what to do next.
    pub fn step(&mut self, sys: &mut dyn System) -> Step {
        self.running = None;
        loop {
            // Commit actions when the script ends, rollback ones when it
            // failed.
            if let Some((step, script)) = self.due.pop_front() {
                self.note(format!("custom action {} ({:?}) runs from the script, CustomActionData {:?}", script.action, script.execution, script.data));
                self.running = Some(script);
                return step;
            }
            if self.rolling_back {
                self.rollback(sys);
            }
            self.rolling_back = false;
            let Some((action, condition)) = self.queue.pop() else {
                // A sequence without InstallFinalize: the script ends here.
                if !self.commits.is_empty() && self.result == ERROR_SUCCESS {
                    self.end_script();
                    continue;
                }
                return Step::Done(self.finish());
            };
            if !self.condition(&condition) {
                continue;
            }
            match self.action(sys, &action) {
                Ok(Step::Next) => continue,
                Ok(other) => return other,
                Err(code) => return self.fail(sys, &action, code),
            }
        }
    }

    fn finish(&mut self) -> u32 {
        self.undo.clear();
        if self.result == ERROR_SUCCESS && self.reboot {
            ERROR_SUCCESS_REBOOT_REQUIRED
        } else {
            self.result
        }
    }

    /// What a custom action the caller ran returned (ERROR_SUCCESS to go
    /// on).
    pub fn custom_done(&mut self, sys: &mut dyn System, action: &str, code: u32, ignore: bool) -> Step {
        // A rollback action's failure stops nothing: the install has
        // failed already.
        let ignore = ignore || self.rolling_back;
        if code != 0 {
            selfreg::failed(self, action, code);
        }
        self.running = None;
        match code {
            0 | 1 if !ignore => Step::Next,
            _ if ignore => Step::Next,
            // ERROR_NO_MORE_ITEMS: skip the rest; ERROR_INSTALL_USEREXIT.
            259 => {
                self.queue.clear();
                Step::Next
            }
            1602 => self.fail(sys, action, ERROR_INSTALL_USEREXIT),
            _ => self.fail(sys, action, ERROR_INSTALL_FAILURE),
        }
    }

    /// Stop: undo what was done, the result `code`.
    /// The rollback custom actions scheduled run then, the last first, as
    /// the rollback script runs them (#673): `Step::Next` until they have.
    pub fn fail(&mut self, sys: &mut dyn System, action: &str, code: u32) -> Step {
        self.note(format!("action {action} failed ({code}); rolling back"));
        self.queue.clear();
        self.commits.clear();
        self.running = None;
        if self.rolling_back {
            // Stopped while rolling back: the rest is not run.
            self.due.clear();
        } else {
            self.due = self.rollbacks.drain(..).rev().collect();
        }
        self.result = code;
        if self.due.is_empty() {
            self.rollback(sys);
            Step::Done(code)
        } else {
            // The rollback actions run first, while what the install
            // changed is still there (a module registered is unregistered
            // before its file goes); then the changes are undone.
            self.rolling_back = true;
            Step::Next
        }
    }

    /// The script is done: its commit actions run, its rollback ones are
    /// dropped.
    fn end_script(&mut self) {
        self.rollbacks.clear();
        self.due.extend(self.commits.drain(..));
    }

    fn rollback(&mut self, sys: &mut dyn System) {
        while let Some(undo) = self.undo.pop() {
            match undo {
                Undo::File(path, Some(data)) => {
                    let _ = sys.write(&path, &data);
                }
                Undo::File(path, None) => {
                    sys.delete(&path);
                }
                Undo::Dir(path) => {
                    sys.remove_dir(&path);
                }
                Undo::Value(key, name, Some((kind, data))) => sys.reg_set(&key, &name, kind, &data),
                Undo::Value(key, name, None) => sys.reg_delete_value(&key, &name),
                Undo::Key(key) => sys.reg_delete_tree(&key),
                Undo::Service(name, control) => {
                    let _ = sys.control_service(&name, &control);
                }
            }
        }
    }

    // ── Files and registry, remembered for rollback ──

    fn write_file(&mut self, sys: &mut dyn System, path: &str, data: &[u8]) -> Result<(), u32> {
        let before = sys.read(path);
        sys.write(path, data)?;
        self.undo.push(Undo::File(path.into(), before));
        Ok(())
    }

    fn delete_file(&mut self, sys: &mut dyn System, path: &str) {
        if let Some(before) = sys.read(path) {
            if sys.delete(path) {
                self.undo.push(Undo::File(path.into(), Some(before)));
            }
        }
    }

    fn make_dir(&mut self, sys: &mut dyn System, path: &str) {
        // Each missing folder on the way, outermost first.
        let mut missing = Vec::new();
        let mut current = path.trim_end_matches('\\').to_string();
        while current.len() > 3 && !sys.exists(&current) {
            missing.push(current.clone());
            match current.rsplit_once('\\') {
                Some((parent, _)) => current = parent.into(),
                None => break,
            }
        }
        for dir in missing.into_iter().rev() {
            if sys.create_dir(&dir).is_ok() {
                self.undo.push(Undo::Dir(dir));
            }
        }
    }

    fn set_value(&mut self, sys: &mut dyn System, key: &str, name: &str, kind: u32, data: &[u8]) {
        let before = sys.reg_get(key, name);
        let existed = before.is_some() || !sys.reg_value_names(key).is_empty() || !sys.reg_subkeys(key).is_empty();
        sys.reg_set(key, name, kind, data);
        if !existed {
            self.undo.push(Undo::Key(key.into()));
        }
        self.undo.push(Undo::Value(key.into(), name.into(), before));
    }

    fn delete_value(&mut self, sys: &mut dyn System, key: &str, name: &str) {
        if let Some(before) = sys.reg_get(key, name) {
            sys.reg_delete_value(key, name);
            self.undo.push(Undo::Value(key.into(), name.into(), Some(before)));
        }
    }

    /// A component's registry key in its view: a 32-bit component's
    /// (no `msidbComponentAttributes64bit`) `HKLM\SOFTWARE` keys are the
    /// 32-bit view's, as 64-bit Windows' installer writes them (#465).
    fn component_key(&self, component: &str, key: String) -> String {
        let x64 = self.components.get(component).is_some_and(|c| c.attributes & 0x100 != 0);
        if x64 { key } else { crate::win32::registry::wow64_key(&key) }
    }

    /// A registry root of the Registry table's numbering.
    fn root(&self, root: i32) -> &'static str {
        match root {
            0 => "HKEY_CLASSES_ROOT",
            1 => "HKEY_CURRENT_USER",
            2 => "HKEY_LOCAL_MACHINE",
            3 => "HKEY_USERS",
            _ if self.per_machine() => "HKEY_LOCAL_MACHINE",
            _ => "HKEY_CURRENT_USER",
        }
    }

    // ── Actions ──

    fn action(&mut self, sys: &mut dyn System, action: &str) -> Result<Step, u32> {
        let description = match action {
            "InstallFiles" => "Copying new files",
            "WriteRegistryValues" => "Writing system registry values",
            "RemoveFiles" => "Removing files",
            "RemoveRegistryValues" => "Removing system registry values",
            "RegisterProduct" => "Registering product",
            "PublishProduct" => "Publishing product information",
            "CreateShortcuts" => "Creating shortcuts",
            _ => "",
        };
        self.messages.push(Message::ActionStart(action.into(), description.into()));
        if let Some(record) = self.db.records("CustomAction").into_iter().find(|r| r.str("Action") == action) {
            let kind = record.int("Type").unwrap_or(0) as u32;
            let (source, target) = (record.str("Source").to_string(), record.str("Target").to_string());
            return self.custom(action, kind, &source, &target);
        }
        match action {
            "AppSearch" => self.app_search(sys),
            "LaunchConditions" => {
                let db = self.db.clone();
                for record in db.records("LaunchCondition") {
                    if !self.condition(record.str("Condition")) {
                        let text = self.format(record.str("Description"));
                        self.messages.push(Message::Error(text.clone()));
                        self.note(format!("launch condition failed: {text}"));
                        return Err(ERROR_INSTALL_FAILURE);
                    }
                }
            }
            "FindRelatedProducts" => self.find_related(sys),
            "CostInitialize" | "FileCost" => {}
            "CostFinalize" => self.cost_finalize(sys)?,
            "InstallValidate" => {
                let total: i64 = self
                    .db
                    .records("File")
                    .iter()
                    .filter(|r| self.components.get(r.str("Component_")).is_some_and(|c| c.request == Request::Local))
                    .map(|r| r.int("FileSize").unwrap_or(0) as i64)
                    .sum();
                self.messages.push(Message::Progress([0, total.min(i32::MAX as i64) as i32 + 1000, 0, 0]));
                self.check_space(sys)?;
            }
            "RemoveExistingProducts" => self.remove_existing(sys)?,
            "CreateFolders" => {
                let db = self.db.clone();
                for record in db.records("CreateFolder") {
                    let wanted = self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Local);
                    if let (true, Some(dir)) = (wanted, self.dirs.get(record.str("Directory_")).cloned()) {
                        self.make_dir(sys, &dir);
                    }
                }
            }
            "RemoveFolders" => {
                let db = self.db.clone();
                for record in db.records("CreateFolder") {
                    let gone = self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Absent);
                    if let (true, Some(dir)) = (gone, self.dirs.get(record.str("Directory_")).cloned()) {
                        sys.remove_dir(&dir);
                    }
                }
            }
            "InstallFiles" => self.install_files(sys)?,
            "RemoveFiles" => self.remove_files(sys),
            "DuplicateFiles" => self.duplicate_files(sys)?,
            "WriteRegistryValues" => self.write_registry(sys),
            "RemoveRegistryValues" => self.remove_registry(sys),
            "CreateShortcuts" => self.create_shortcuts(sys),
            "RemoveShortcuts" => {
                let db = self.db.clone();
                for record in db.records("Shortcut") {
                    let gone = self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Absent);
                    if let (true, Some(dir)) = (gone, self.dirs.get(record.str("Directory_")).cloned()) {
                        sys.delete(&format!("{dir}{}.lnk", long_name(record.str("Name"))));
                    }
                }
            }
            "WriteEnvironmentStrings" | "RemoveEnvironmentStrings" => self.environment(sys, action == "RemoveEnvironmentStrings"),
            "WriteIniValues" => self.write_ini(sys)?,
            "RemoveIniValues" => self.remove_ini(sys)?,
            "SelfRegModules" | "SelfUnregModules" => self.self_reg(action == "SelfUnregModules"),
            "InstallServices" => self.install_services(sys)?,
            "StartServices" | "StopServices" | "DeleteServices" => self.control_services(sys, action)?,
            "MoveFiles" => self.move_files(sys)?,
            "RemoveDuplicateFiles" => self.remove_duplicates(sys),
            "RegisterFonts" | "UnregisterFonts" => self.fonts(sys, action == "UnregisterFonts"),
            "RegisterProduct" | "PublishProduct" | "PublishFeatures" | "RegisterUser" => {
                if action == "PublishProduct" {
                    self.publish(sys);
                }
            }
            "UnpublishFeatures" | "ProcessComponents" | "InstallInitialize" | "InstallExecute" | "InstallExecuteAgain"
            | "ValidateProductID" | "MigrateFeatureStates" | "AllocateRegistrySpace" | "ResolveSource" | "ScheduleReboot"
            | "RegisterTypeLibraries" | "UnregisterTypeLibraries" | "RegisterClassInfo"
            | "UnregisterClassInfo" | "RegisterProgIdInfo" | "UnregisterProgIdInfo" | "RegisterExtensionInfo"
            | "UnregisterExtensionInfo" | "RegisterMIMEInfo" | "UnregisterMIMEInfo"
            | "BindImage" | "IsolateComponents"
            | "MsiPublishAssemblies" | "MsiUnpublishAssemblies" | "PatchFiles"
            | "SetODBCFolders" | "InstallODBC" | "RemoveODBC"
            | "MsiConfigureServices" | "PublishComponents" | "UnpublishComponents" | "RegisterComPlus"
            | "UnregisterComPlus" | "CCPSearch" | "RMCCPSearch" | "InstallSFPCatalogFile" | "CreateFolders2" => {}
            "ForceReboot" => self.reboot = true,
            "InstallFinalize" => {
                self.undo.clear();
                self.end_script();
                if self.removing() {
                    let code = self.product_code();
                    products::unregister(sys, &code, self.per_machine());
                } else {
                    self.register(sys);
                }
            }
            other => self.note(format!("action {other}: skipped")),
        }
        self.messages.push(Message::Progress([2, 1000, 0, 0]));
        Ok(Step::Next)
    }

    /// Whether the files to install fit on their volumes, as costing finds
    /// before anything is written: Windows Installer stops there ("Out of
    /// disk space"), not when a drive is full half-way (#482).
    fn check_space(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        if self.removing() || !self.prop("REINSTALL").is_empty() || !self.prop("Installed").is_empty() {
            return Ok(());
        }
        // Each volume's need: its files and the folders they go in, each
        // in whole clusters of the volume (#482: LibreOffice's 1.35 GB of
        // files took 1.7 GB in a drive C: of clusters of 32 KiB).
        let mut files: BTreeMap<String, (Vec<u64>, BTreeSet<String>)> = BTreeMap::new();
        for record in self.db.records("File") {
            let Some(component) = self.components.get(record.str("Component_")).filter(|c| c.request == Request::Local) else { continue };
            let Some(dir) = self.dirs.get(&component.directory) else { continue };
            let volume = match dir.as_bytes() {
                [letter, b':', ..] if letter.is_ascii_alphabetic() => format!("{}:", letter.to_ascii_uppercase() as char),
                _ => continue,
            };
            let entry = files.entry(volume).or_default();
            entry.0.push(record.int("FileSize").unwrap_or(0).max(0) as u64);
            entry.1.insert(dir.to_ascii_lowercase());
        }
        for (volume, (sizes, dirs)) in files {
            let Some((free, cluster)) = sys.free_space(&format!("{volume}\\")) else { continue };
            let cluster = u64::from(cluster.max(512));
            let new_dirs = dirs.iter().filter(|dir| !sys.exists(dir.trim_end_matches('\\'))).count() as u64;
            let need = sizes.iter().map(|size| size.div_ceil(cluster) * cluster).sum::<u64>() + new_dirs * cluster;
            self.note(format!("InstallValidate: {volume} needs {} KB of {} KB free", need / 1024, free / 1024));
            if need > free {
                self.set_prop("OutOfDiskSpace", "1");
                let text = format!(
                    "Out of disk space -- Volume: '{volume}'; required space: {} KB; available space: {} KB. Free some disk space and retry.",
                    need / 1024,
                    free / 1024
                );
                self.messages.push(Message::Error(text.clone()));
                self.note(text);
                return Err(ERROR_INSTALL_FAILURE);
            }
        }
        Ok(())
    }

    fn custom(&mut self, action: &str, kind: u32, source: &str, target: &str) -> Result<Step, u32> {
        match kind & 0x3F {
            // A property, a directory: formatted text.
            51 => {
                let value = self.format(target);
                self.set_prop(source, &value);
            }
            35 => {
                let value = with_slash(&self.format(target));
                self.dirs.insert(source.into(), value.clone());
                self.set_prop(source, &value);
            }
            // An error: its formatted text, and the install stops.
            19 => {
                let text = self.format(target);
                self.messages.push(Message::Error(text.clone()));
                self.note(format!("{action}: {text}"));
                return Err(ERROR_INSTALL_FAILURE);
            }
            // DLLs and programs: for the caller.
            1 | 2 | 17 | 18 | 34 | 50 => {
                let source = match kind & 0x3F {
                    // A file of the package (installed by now).
                    17 | 18 => self.file_path(source).unwrap_or_default(),
                    34 => self.dirs.get(source).cloned().unwrap_or_default(),
                    50 => self.prop(source),
                    _ => source.into(),
                };
                let step = Step::Custom { action: action.into(), kind, source, target: self.format(target) };
                let execution = Execution::of(kind);
                if execution == Execution::Immediate {
                    return Ok(step);
                }
                // In the script: what it will know is written now.
                let script = InScript {
                    action: action.into(),
                    execution,
                    data: self.prop(action),
                    product_code: self.prop("ProductCode"),
                    user_sid: self.prop("UserSID"),
                };
                match execution {
                    Execution::Rollback => self.rollbacks.push((step, script)),
                    Execution::Commit => self.commits.push((step, script)),
                    _ => {
                        self.note(format!("custom action {action} (deferred), CustomActionData {:?}", script.data));
                        self.running = Some(script);
                        return Ok(step);
                    }
                }
            }
            other => self.note(format!("custom action {action} (type {other}): not supported, skipped")),
        }
        Ok(Step::Next)
    }

    fn app_search(&mut self, sys: &mut dyn System) {
        let db = self.db.clone();
        for record in db.records("AppSearch") {
            let (property, signature) = (record.str("Property"), record.str("Signature_"));
            // (`search`: RegLocator, CompLocator, IniLocator, DrLocator.)
            if let Some(found) = self.locate(sys, signature, 0) {
                self.note(format!("AppSearch: {property} = {found}"));
                self.set_prop(property, &found);
            }
        }
    }

    /// What a CompLocator search finds (see `app_search`).
    fn component_search(&self, sys: &mut dyn System, component: &str, kind: i32, signature: &str) -> Option<String> {
        let (_, key_path) = products::component(sys, component, None)?;
        if key_path.is_empty() || key_path.starts_with(|c: char| c.is_ascii_digit()) {
            return None; // a registry key path
        }
        let folder = if kind & 1 == 0 || key_path.ends_with('\\') {
            with_slash(&key_path)
        } else {
            with_slash(key_path.rsplit_once('\\')?.0)
        };
        match self.db.records("Signature").into_iter().find(|r| r.str("Signature") == signature) {
            Some(file) => {
                let name = file.str("FileName");
                let name = name.rsplit('|').next().unwrap_or(name);
                let path = format!("{folder}{name}");
                sys.exists(&path).then_some(path)
            }
            None => sys.exists(folder.trim_end_matches('\\')).then_some(folder),
        }
    }

    fn find_related(&mut self, sys: &mut dyn System) {
        let mine = version(&self.prop("ProductVersion"));
        let code = self.product_code();
        let db = self.db.clone();
        for record in db.records("Upgrade") {
            let attributes = record.int("Attributes").unwrap_or(0);
            let (min, max) = (record.str("VersionMin"), record.str("VersionMax"));
            let property = record.str("ActionProperty").to_string();
            for product in products::related(sys, record.str("UpgradeCode")) {
                if product.eq_ignore_ascii_case(&code) {
                    continue;
                }
                let theirs = version(&products::info(sys, &product, "VersionString").unwrap_or_default());
                let above = min.is_empty() || if attributes & 0x100 != 0 { theirs >= version(min) } else { theirs > version(min) };
                let below = max.is_empty() || if attributes & 0x200 != 0 { theirs <= version(max) } else { theirs < version(max) };
                if above && below {
                    let mut list = self.prop(&property);
                    if !list.is_empty() {
                        list.push(';');
                    }
                    list.push_str(&product);
                    self.note(format!("FindRelatedProducts: {product} sets {property}"));
                    self.set_prop(&property, &list);
                    let _ = mine;
                }
            }
        }
    }

    fn remove_existing(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        if self.removing() {
            return Ok(());
        }
        let mut codes = Vec::new();
        let db = self.db.clone();
        for record in db.records("Upgrade") {
            let attributes = record.int("Attributes").unwrap_or(0);
            if attributes & 0x2 != 0 {
                continue;
            }
            for code in self.prop(record.str("ActionProperty")).split(';').filter(|c| !c.is_empty()) {
                codes.push((code.to_string(), attributes & 0x4 != 0));
            }
        }
        for (code, ignore_failure) in codes {
            self.note(format!("RemoveExistingProducts: {code}"));
            let result = uninstall(sys, &code, &self.system_properties());
            if result != ERROR_SUCCESS && !ignore_failure {
                return Err(result);
            }
        }
        Ok(())
    }

    /// The system properties this session started with (for nested
    /// sessions).
    fn system_properties(&self) -> Vec<(String, String)> {
        SYSTEM_NAMES.iter().filter_map(|&n| self.props.get(n).map(|v| (n.to_string(), v.clone()))).collect()
    }

    /// Resolve the directories and decide features and components.
    fn cost_finalize(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        // An installed product's removal or repair: its files are in the
        // folders it was installed with (#483).
        let code = self.product_code();
        let props = self.props.clone();
        let system = |name: &str| props.get(name).cloned().unwrap_or_default();
        if let Some(folders) = products::installed_folders(sys, &code, &system).filter(|_| !code.is_empty()) {
            for (name, folder) in folders {
                if !folder.is_empty() {
                    self.props.insert(name.into(), folder);
                }
            }
        }
        let rows: Vec<(String, String, String)> = self
            .db
            .records("Directory")
            .iter()
            .map(|r| (r.str("Directory").into(), r.str("Directory_Parent").into(), r.str("DefaultDir").into()))
            .collect();
        let root = self.props.get("TARGETDIR").cloned().unwrap_or_else(|| self.prop("ROOTDRIVE"));
        let source_root = self.prop("SourceDir");
        let mut pending = rows.clone();
        let mut guard = 0;
        while !pending.is_empty() && guard < 1000 {
            guard += 1;
            pending.retain(|(key, parent, default)| {
                let (target, source) = default.split_once(':').unwrap_or((default.as_str(), default.as_str()));
                let (parent_target, parent_source) = if parent.is_empty() || parent == key {
                    (with_slash(&root), source_root.clone())
                } else {
                    match (self.dirs.get(parent), self.source_dirs.get(parent)) {
                        (Some(t), Some(s)) => (t.clone(), s.clone()),
                        _ => return true,
                    }
                };
                let join = |base: &str, name: &str| -> String {
                    let name = long_name(name);
                    if name == "." || name.is_empty() || name.eq_ignore_ascii_case("SourceDir") || name.eq_ignore_ascii_case("SOURCEDIR") {
                        base.to_string()
                    } else {
                        format!("{base}{name}\\")
                    }
                };
                // A property of the directory's name says where it is.
                let target_path = match self.props.get(key.as_str()).filter(|v| !v.is_empty()) {
                    Some(set) => with_slash(set),
                    None if parent.is_empty() || parent == key => with_slash(&root),
                    None => join(&parent_target, target),
                };
                let source_path = if parent.is_empty() || parent == key { source_root.clone() } else { join(&parent_source, source) };
                self.dirs.insert(key.clone(), target_path);
                self.source_dirs.insert(key.clone(), source_path);
                false
            });
        }
        let resolved: Vec<(String, String)> = self.dirs.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (key, path) in resolved {
            self.props.insert(key, path);
        }
        // Features: level, conditions, what was asked for.
        let install_level: i32 = self.prop("INSTALLLEVEL").parse().unwrap_or(1);
        let removing = self.removing();
        let code = self.product_code();
        let installed = !code.is_empty() && products::is_installed(sys, &code);
        let add_local = self.prop("ADDLOCAL");
        let remove = self.prop("REMOVE");
        let listed = |list: &str, name: &str| list.eq_ignore_ascii_case("ALL") || list.split(',').any(|f| f.trim() == name);
        let db = self.db.clone();
        for record in db.records("Feature") {
            let name = record.str("Feature").to_string();
            let mut level = record.int("Level").unwrap_or(0);
            for row in self.db.records("Condition") {
                if row.str("Feature_") == name && self.condition(row.str("Condition")) {
                    level = row.int("Level").unwrap_or(level);
                }
            }
            let request = if removing || (listed(&remove, &name) && !remove.is_empty()) {
                Request::Absent
            } else if (level > 0 && level <= install_level) || listed(&add_local, &name) && !add_local.is_empty() {
                Request::Local
            } else {
                Request::Nothing
            };
            self.features.insert(name, FeatureState { parent: record.str("Feature_Parent").into(), level, request, installed });
        }
        self.choose_components(installed);
        let chosen: Vec<&String> = self.components.iter().filter(|(_, c)| c.request != Request::Nothing).map(|(n, _)| n).collect();
        let summary = format!("CostFinalize: {} of {} components to {}", chosen.len(), self.components.len(), if removing { "remove" } else { "install" });
        self.note(summary);
        Ok(())
    }

    /// Each component's action, from its features' (what CostFinalize
    /// decides, and again after `MsiSetFeatureState`); `installed`: whether
    /// the product is.
    fn choose_components(&mut self, installed: bool) {
        let db = self.db.clone();
        // Each component's features (LibreOffice: 6000 components, each
        // compared with every row before, #482).
        let mut features_of: HashMap<&str, Vec<&str>> = HashMap::new();
        for row in db.records("FeatureComponents") {
            features_of.entry(row.str("Component_")).or_default().push(row.str("Feature_"));
        }
        for record in db.records("Component") {
            let name = record.str("Component").to_string();
            let features: Vec<Request> = features_of
                .get(name.as_str())
                .into_iter()
                .flatten()
                .filter_map(|feature| self.features.get(*feature).map(|f| f.request))
                .collect();
            let attributes = record.int("Attributes").unwrap_or(0);
            let mut request = if features.contains(&Request::Local) {
                Request::Local
            } else if features.contains(&Request::Absent) {
                Request::Absent
            } else {
                Request::Nothing
            };
            if request == Request::Local && !self.condition(record.str("Condition")) {
                request = Request::Nothing;
            }
            // Permanent components stay; a product not installed has
            // nothing to remove (LibreOffice's SelectLanguage sets the
            // language packs it does not want absent, #667).
            if request == Request::Absent && (attributes & 0x10 != 0 || !installed) {
                request = Request::Nothing;
            }
            self.components.insert(
                name,
                ComponentState {
                    id: record.str("ComponentId").into(),
                    directory: record.str("Directory_").into(),
                    attributes,
                    key_path: record.str("KeyPath").into(),
                    request,
                    installed,
                },
            );
        }
    }

    /// A feature's installed state and action, as `MsiGetFeatureState`
    /// gives them (INSTALLSTATE_LOCAL 3, ABSENT 2, UNKNOWN -1); `None` for
    /// a feature the package lacks, or before CostFinalize.
    pub fn feature_states(&self, name: &str) -> Option<(i32, i32)> {
        let feature = self.features.get(name)?;
        Some((if feature.installed { 3 } else { 2 }, request_number(feature.request)))
    }

    /// A component's, as `MsiGetComponentState` gives them.
    pub fn component_states(&self, name: &str) -> Option<(i32, i32)> {
        let component = self.components.get(name)?;
        Some((if component.installed { 3 } else { 2 }, request_number(component.request)))
    }

    /// `MsiSetFeatureState`: the feature is to be installed (LOCAL 3,
    /// SOURCE 4, DEFAULT 5) or removed (ABSENT 2); its components follow.
    /// Whether it is a feature of the package (after CostFinalize).
    pub fn set_feature_state(&mut self, name: &str, state: i32) -> Option<()> {
        let request = match state {
            2 => Request::Absent,
            3..=5 => Request::Local,
            _ => return None,
        };
        self.features.get_mut(name)?.request = request;
        // (Each feature's installed state is the product's.)
        let installed = self.features.values().any(|f| f.installed);
        self.choose_components(installed);
        Some(())
    }

    /// `MsiSetComponentState`.
    pub fn set_component_state(&mut self, name: &str, state: i32) -> Option<()> {
        let request = match state {
            2 => Request::Absent,
            3..=5 => Request::Local,
            _ => return None,
        };
        self.components.get_mut(name)?.request = request;
        Some(())
    }

    /// The cabinet holding sequence number `sequence`, as bytes.
    fn cabinet(&self, sys: &mut dyn System, sequence: i32, cache: &mut HashMap<String, CabSet>) -> Result<String, u32> {
        let mut media: Vec<(i32, String)> = self.db.records("Media").iter().map(|r| (r.int("LastSequence").unwrap_or(0), r.str("Cabinet").to_string())).collect();
        media.sort_by_key(|(last, _)| *last);
        let (_, cabinet) = media.into_iter().find(|(last, _)| *last >= sequence).ok_or(ERROR_INSTALL_FAILURE)?;
        if cache.contains_key(&cabinet) {
            return Ok(cabinet);
        }
        let source = self.prop("SourceDir");
        let set = if let Some(stream) = cabinet.strip_prefix('#') {
            // A cached package has none (#482): the one it came from has.
            let data = match self.db.raw_stream(stream) {
                Some(data) => data,
                None => self.original_stream(sys, stream).ok_or(ERROR_INSTALL_SOURCE_ABSENT)?,
            };
            CabSet::read_owned(data, |next| self.db.raw_stream(next).ok_or_else(|| CabError(format!("missing {next}"))))
        } else {
            let data = sys.read(&format!("{source}{cabinet}")).ok_or_else(|| {
                ERROR_INSTALL_SOURCE_ABSENT
            })?;
            CabSet::read_owned(data, |next| sys.read(&format!("{source}{next}")).ok_or_else(|| CabError(format!("missing {next}"))))
        };
        let set = set.map_err(|error| {
            if std::env::var_os("OTW_TRACE_MSI").is_some() {
                eprintln!("[msi] cabinet {cabinet}: {error}");
            }
            ERROR_INSTALL_FAILURE
        })?;
        cache.insert(cabinet.clone(), set);
        Ok(cabinet)
    }

    /// A stream of the package the product was installed from (its
    /// source), for a session on the cached package, which has no
    /// embedded cabinets.
    fn original_stream(&self, sys: &mut dyn System, stream: &str) -> Option<Vec<u8>> {
        let code = self.product_code();
        let source = products::info(sys, &code, "InstallSource").filter(|s| !s.is_empty())?;
        let name = products::info(sys, &code, "PackageName").filter(|s| !s.is_empty())?;
        let bytes = sys.read(&format!("{}{name}", with_slash(&source)))?;
        Database::open(bytes).ok()?.raw_stream(stream)
    }

    fn install_files(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        let compressed_package = self.db.summary.words & 2 != 0;
        let mut files: Vec<(i32, String, String, String, i32, i32, String)> = self
            .db
            .records("File")
            .iter()
            .map(|r| {
                (
                    r.int("Sequence").unwrap_or(0),
                    r.str("File").into(),
                    r.str("Component_").into(),
                    long_name(r.str("FileName")).into(),
                    r.int("Attributes").unwrap_or(0),
                    r.int("FileSize").unwrap_or(0),
                    r.str("Version").into(),
                )
            })
            .collect();
        files.sort_by_key(|f| f.0);
        let mut cabinets: HashMap<String, CabSet> = HashMap::new();
        // Each cabinet's files by name.
        let mut indexes: HashMap<String, HashMap<String, (usize, u32, u32)>> = HashMap::new();
        let mut plan: Vec<FileCopy> = Vec::new();
        for (sequence, key, component, name, attributes, size, file_version) in files {
            let Some(state) = self.components.get(&component) else { continue };
            if state.request != Request::Local {
                continue;
            }
            let directory = state.directory.clone();
            let Some(dir) = self.dirs.get(&directory).cloned() else {
                return Err(ERROR_INSTALL_FAILURE);
            };
            let compressed = if attributes & 0x2000 != 0 { false } else { attributes & 0x4000 != 0 || compressed_package };
            let source = if compressed {
                let cabinet = self.cabinet(sys, sequence, &mut cabinets)?;
                let index = indexes.entry(cabinet.clone()).or_insert_with(|| {
                    cabinets[&cabinet].files.iter().map(|f| (f.name.clone(), (f.folder, f.offset, f.size))).collect()
                });
                let Some(&(folder, offset, length)) = index.get(&key) else {
                    self.note(format!("InstallFiles: {key} is not in {cabinet}"));
                    return Err(ERROR_INSTALL_FAILURE);
                };
                Source::Cabinet { cabinet, folder, offset, length }
            } else {
                let source = self.source_dirs.get(&directory).cloned().unwrap_or_default();
                Source::Loose(format!("{source}{name}"))
            };
            plan.push(FileCopy { dir, name, size, attributes, version: file_version, source });
        }
        // The files of one cabinet's folder, one after another as their
        // sequence numbers go, from one pass over the folder.
        let mut i = 0;
        while i < plan.len() {
            let Source::Cabinet { cabinet, folder, .. } = &plan[i].source else {
                let Source::Loose(path) = &plan[i].source else { unreachable!() };
                let data = sys.read(path).ok_or(ERROR_INSTALL_SOURCE_ABSENT)?;
                let copy = plan[i].clone();
                self.place(sys, &copy, &data)?;
                i += 1;
                continue;
            };
            let (cabinet, folder) = (cabinet.clone(), *folder);
            let mut end = i + 1;
            while end < plan.len() && matches!(&plan[end].source, Source::Cabinet { cabinet: c, folder: f, .. } if *c == cabinet && *f == folder) {
                end += 1;
            }
            let group: Vec<FileCopy> = plan[i..end].to_vec();
            self.unpack(sys, &cabinets[&cabinet], folder, &group)?;
            i = end;
        }
        Ok(())
    }

    /// Copy `group`, files of one folder of `set`, from one pass over the
    /// folder's data: each file is written as soon as its bytes are
    /// unpacked, and the folder is never held whole (#482).
    fn unpack(&mut self, sys: &mut dyn System, set: &CabSet, folder: usize, group: &[FileCopy]) -> Result<(), u32> {
        let mut feed = Feed::new(group);
        // An empty folder's empty files.
        let mut result = Ok(());
        if feed.deliver(self, sys, &[]) {
            result = set.stream_folder(folder, &mut |chunk| {
                sys.breathe();
                Ok(feed.deliver(self, sys, chunk))
            });
        }
        if let Some(code) = feed.failure {
            return Err(code);
        }
        if let Err(error) = result {
            self.note(format!("InstallFiles: folder {folder}: {error}"));
            return Err(ERROR_INSTALL_FAILURE);
        }
        if feed.done < group.len() {
            self.note(format!("InstallFiles: {} files are outside their folder", group.len() - feed.done));
            return Err(ERROR_INSTALL_FAILURE);
        }
        Ok(())
    }

    /// Write a file of the package where it goes, unless a newer copy is
    /// there.
    fn place(&mut self, sys: &mut dyn System, copy: &FileCopy, data: &[u8]) -> Result<(), u32> {
        let (dir, name, size) = (&copy.dir, &copy.name, copy.size);
        let target = format!("{dir}{name}");
        self.messages.push(Message::ActionData(format!("File: {name}, Directory: {dir}, Size: {size}")));
        // A newer copy already there stays.
        if !copy.version.is_empty() && copy.version.contains('.') {
            if let Some(existing) = sys.read(&target).and_then(|bytes| crate::win32::version::file_version_of(&bytes)) {
                if existing > version(&copy.version) {
                    self.note(format!("InstallFiles: {target} is newer, kept"));
                    return Ok(());
                }
            }
        }
        self.make_dir(sys, dir);
        self.write_file(sys, &target, data)?;
        // msidbFileAttributesReadOnly, Hidden, System: the file's
        // FILE_ATTRIBUTE_* of the same values (#773).
        let attributes = copy.attributes as u32 & FILE_ATTRIBUTES;
        if attributes != 0 {
            sys.set_attributes(&target, attributes);
            self.note(format!("InstallFiles: {target} gets attributes {attributes:#x}"));
        }
        self.note(format!("InstallFiles: {target} ({} bytes)", data.len()));
        self.messages.push(Message::Progress([2, size.max(0), 0, 0]));
        Ok(())
    }

    fn duplicate_files(&mut self, sys: &mut dyn System) -> Result<(), u32> {
        let db = self.db.clone();
        for record in db.records("DuplicateFile") {
            let wanted = self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Local);
            let Some((source, copy)) = self.duplicate_of(&record).filter(|_| wanted) else { continue };
            if let Some(data) = sys.read(&source) {
                if let Some((dir, _)) = copy.rsplit_once('\\') {
                    self.make_dir(sys, dir);
                }
                self.write_file(sys, &copy, &data)?;
            }
        }
        Ok(())
    }

    fn remove_files(&mut self, sys: &mut dyn System) {
        // The package's own files of components going away.
        let files: Vec<(String, String)> = self.db.records("File").iter().map(|r| (r.str("File").into(), r.str("Component_").into())).collect();
        for (key, component) in files {
            if self.components.get(&component).is_some_and(|c| c.request == Request::Absent) {
                if let Some(path) = self.file_path(&key) {
                    self.delete_file(sys, &path);
                    self.note(format!("RemoveFiles: {path}"));
                }
            }
        }
        // RemoveFile rows: 1 on install, 2 on removal, 3 both.
        let db = self.db.clone();
        for record in db.records("RemoveFile") {
            let Some(state) = self.components.get(record.str("Component_")).cloned() else { continue };
            let mode = record.int("InstallMode").unwrap_or(0);
            let applies = (state.request == Request::Local && mode & 1 != 0) || (state.request == Request::Absent && mode & 2 != 0);
            let folder = record.str("DirProperty");
            let Some(dir) = self.props.get(folder).cloned().or_else(|| self.dirs.get(folder).cloned()).filter(|_| applies) else { continue };
            let pattern = long_name(record.str("FileName")).to_string();
            if pattern.is_empty() {
                sys.remove_dir(&dir);
                continue;
            }
            for name in sys.list(&dir, &pattern) {
                let path = format!("{}{name}", with_slash(&dir));
                self.delete_file(sys, &path);
            }
        }
        // Folders of removed components, if they are empty now.
        let mut dirs: Vec<String> = self
            .components
            .values()
            .filter(|c| c.request == Request::Absent)
            .filter_map(|c| self.dirs.get(&c.directory).cloned())
            .collect();
        dirs.sort_by_key(|d| core::cmp::Reverse(d.len()));
        dirs.dedup();
        for dir in dirs {
            sys.remove_dir(&dir);
        }
    }

    /// A Registry table value: its type and data.
    fn registry_value(&self, value: &str) -> (u32, Vec<u8>) {
        if let Some(hex) = value.strip_prefix("#x").or_else(|| value.strip_prefix("#X")) {
            let digits: Vec<u8> = hex.bytes().filter(|b| b.is_ascii_hexdigit()).collect();
            let bytes = digits.chunks(2).map(|p| u8::from_str_radix(core::str::from_utf8(p).unwrap_or("0"), 16).unwrap_or(0)).collect();
            return (REG_BINARY, bytes);
        }
        if let Some(text) = value.strip_prefix("#%") {
            return (REG_EXPAND_SZ, self.format(text).into_bytes());
        }
        if let Some(text) = value.strip_prefix("##") {
            return (REG_SZ, format!("#{}", self.format(text)).into_bytes());
        }
        if let Some(number) = value.strip_prefix('#') {
            let number = self.format(number);
            let parsed = number.trim().parse::<i64>().unwrap_or(0) as u32;
            return (REG_DWORD, parsed.to_le_bytes().to_vec());
        }
        if value.contains("[~]") {
            let text = self.format(value);
            let mut parts: Vec<&str> = text.split('\0').filter(|p| !p.is_empty()).collect();
            if parts.is_empty() {
                parts.push("");
            }
            let mut data = parts.join("\0").into_bytes();
            data.extend_from_slice(&[0, 0]);
            return (REG_MULTI_SZ, data);
        }
        (REG_SZ, self.format(value).into_bytes())
    }

    fn write_registry(&mut self, sys: &mut dyn System) {
        let db = self.db.clone();
        for record in db.records("Registry") {
            if !self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Local) {
                continue;
            }
            let key = format!("{}\\{}", self.root(record.int("Root").unwrap_or(-1)), self.format(record.str("Key")));
            let key = self.component_key(record.str("Component_"), key);
            let name = self.format(record.str("Name"));
            let raw_value = record.str("Value");
            if raw_value.is_empty() && matches!(name.as_str(), "+" | "*" | "-") {
                if name != "-" && sys.reg_value_names(&key).is_empty() && sys.reg_subkeys(&key).is_empty() {
                    sys.reg_create(&key);
                    self.undo.push(Undo::Key(key.clone()));
                }
                continue;
            }
            let (kind, data) = self.registry_value(raw_value);
            self.note(format!("WriteRegistryValues: {key} {name} = {}", String::from_utf8_lossy(&data)));
            self.set_value(sys, &key, &name, kind, &data);
        }
        let db = self.db.clone();
        for record in db.records("RemoveRegistry") {
            if !self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Local) {
                continue;
            }
            let key = format!("{}\\{}", self.root(record.int("Root").unwrap_or(-1)), self.format(record.str("Key")));
            let key = self.component_key(record.str("Component_"), key);
            match self.format(record.str("Name")).as_str() {
                "-" => sys.reg_delete_tree(&key),
                name => self.delete_value(sys, &key, name),
            }
        }
    }

    fn remove_registry(&mut self, sys: &mut dyn System) {
        let db = self.db.clone();
        for record in db.records("Registry") {
            if !self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Absent) {
                continue;
            }
            let key = format!("{}\\{}", self.root(record.int("Root").unwrap_or(-1)), self.format(record.str("Key")));
            let key = self.component_key(record.str("Component_"), key);
            let name = self.format(record.str("Name"));
            if matches!(name.as_str(), "-" | "*") && record.str("Value").is_empty() {
                sys.reg_delete_tree(&key);
                continue;
            }
            if name == "+" {
                continue;
            }
            self.delete_value(sys, &key, &name);
            // A key left empty goes too.
            if sys.reg_value_names(&key).is_empty() && sys.reg_subkeys(&key).is_empty() {
                sys.reg_delete_tree(&key);
            }
        }
    }

    fn create_shortcuts(&mut self, sys: &mut dyn System) {
        let db = self.db.clone();
        for record in db.records("Shortcut") {
            if !self.components.get(record.str("Component_")).is_some_and(|c| c.request == Request::Local) {
                continue;
            }
            let Some(dir) = self.dirs.get(record.str("Directory_")).cloned() else { continue };
            // The target: a feature's key file (advertised), or formatted
            // text.
            let raw = record.str("Target");
            let target = if raw.contains('[') {
                self.format(raw)
            } else {
                let key = self.components.get(record.str("Component_")).map(|c| c.key_path.clone()).unwrap_or_default();
                self.file_path(&key).unwrap_or_default()
            };
            let working = self.dirs.get(record.str("WkDir")).cloned().unwrap_or_default();
            let path = format!("{dir}{}.lnk", long_name(record.str("Name")));
            self.make_dir(sys, &dir);
            let link = Link {
                target: target.clone(),
                arguments: self.format(record.str("Arguments")),
                description: self.format(record.str("Description")),
                directory: working,
                // The icon PublishProduct copies out of the Icon table.
                icon: match record.str("Icon_") {
                    "" => String::new(),
                    icon => self.icon_path(icon),
                },
                icon_index: record.int("IconIndex").unwrap_or(0),
                show: record.int("ShowCmd").map_or(0, |show| show as u32),
            };
            if sys.shortcut(&path, &link).is_ok() {
                self.undo.push(Undo::File(path.clone(), None));
                self.note(format!("CreateShortcuts: {path} -> {target}"));
            }
        }
    }

    /// Where an `Icon` table icon is copied: the product's folder in the
    /// Windows Installer folder, `[WindowsFolder]Installer\[ProductCode]`.
    fn icon_path(&self, icon: &str) -> String {
        format!("{}Installer\\{}\\{icon}", with_slash(&self.prop("WindowsFolder")), self.product_code())
    }

    fn environment(&mut self, sys: &mut dyn System, removing_action: bool) {
        let db = self.db.clone();
        for record in db.records("Environment") {
            let Some(state) = self.components.get(record.str("Component_")).cloned() else { continue };
            let installing = state.request == Request::Local && !removing_action;
            let uninstalling = state.request == Request::Absent && removing_action;
            if !installing && !uninstalling {
                continue;
            }
            // Name: [=+-!*]NAME; Value: [~];value or value;[~] to append.
            let raw = record.str("Name");
            let name = raw.trim_start_matches(['=', '+', '-', '!', '*']).to_string();
            let remove_on_uninstall = raw.contains('-') || !raw.contains('+');
            let machine = raw.contains('*');
            let key = if machine { "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment" } else { "HKEY_CURRENT_USER\\Environment" };
            let value = self.format(record.str("Value"));
            if installing {
                let current = sys.reg_string(key, &name).unwrap_or_default();
                let new = if let Some(append) = value.strip_prefix("\0;") {
                    if current.is_empty() { append.to_string() } else { format!("{current};{append}") }
                } else if let Some(prepend) = value.strip_suffix(";\0") {
                    if current.is_empty() { prepend.to_string() } else { format!("{prepend};{current}") }
                } else {
                    value.clone()
                };
                self.set_value(sys, key, &name, REG_EXPAND_SZ, new.as_bytes());
                sys.set_env(&name, Some(&new));
            } else if remove_on_uninstall {
                self.delete_value(sys, key, &name);
            }
        }
    }

    /// The product in the installer's registry (RegisterProduct and
    /// PublishProduct; written at InstallFinalize).
    fn register(&mut self, sys: &mut dyn System) {
        let code = self.product_code();
        if code.is_empty() {
            return;
        }
        let now = sys.now();
        let components: Vec<(String, String)> = self
            .components
            .values()
            .filter(|c| c.request == Request::Local && !c.id.is_empty())
            .map(|c| {
                let path = if c.attributes & 0x4 != 0 {
                    String::new()
                } else {
                    self.file_path(&c.key_path).or_else(|| self.dirs.get(&c.directory).cloned()).unwrap_or_default()
                };
                (c.id.clone(), path)
            })
            .collect();
        let features: Vec<String> = self.features.iter().filter(|(_, f)| f.request == Request::Local).map(|(n, _)| n.clone()).collect();
        let product = products::Product {
            code: code.clone(),
            name: self.prop("ProductName"),
            version: self.prop("ProductVersion"),
            publisher: self.prop("Manufacturer"),
            language: self.prop("ProductLanguage"),
            upgrade_code: self.prop("UpgradeCode"),
            package_code: self.db.summary.revision.clone(),
            local_package: self.prop("OTW_LocalPackage"),
            source: self.prop("SourceDir"),
            package_name: self.prop("OriginalDatabase").rsplit('\\').next().unwrap_or("").to_string(),
            install_location: self.prop("ARPINSTALLLOCATION"),
            install_date: format!("{:04}{:02}{:02}", now[0], now[1], now[2]),
            system_component: !self.prop("ARPSYSTEMCOMPONENT").is_empty(),
            x64: !self.prop("Msix64").is_empty(),
            no_remove: !self.prop("ARPNOREMOVE").is_empty(),
            size_kb: (self.db.records("File").iter().map(|r| r.int("FileSize").unwrap_or(0) as i64).sum::<i64>() / 1024) as u32,
            help_link: self.prop("ARPHELPLINK"),
            about_link: self.prop("ARPURLINFOABOUT"),
            program_files: self.prop("ProgramFilesFolder"),
            common_files: self.prop("CommonFilesFolder"),
            components,
            features,
        };
        let user = self.prop("UserSID");
        products::register(sys, &product, self.per_machine(), &user);
        self.note(format!("registered product {code}"));
    }

    /// PublishProduct: the `Icon` table's icons copied out for the
    /// product's shortcuts (taken out again when it is removed).
    fn publish(&mut self, sys: &mut dyn System) {
        let db = self.db.clone();
        for record in db.records("Icon") {
            let name = record.str("Name");
            let path = self.icon_path(name);
            if self.removing() {
                self.delete_file(sys, &path);
            } else if let Some(data) = db.raw_stream(&format!("Icon.{name}")) {
                if let Some((dir, _)) = path.rsplit_once('\\') {
                    self.make_dir(sys, dir);
                }
                if self.write_file(sys, &path, &data).is_ok() {
                    self.note(format!("PublishProduct: icon {path}"));
                }
            }
        }
        if self.removing() {
            sys.remove_dir(&self.icon_path("").trim_end_matches('\\').to_string());
        }
    }
}

fn request_number(request: Request) -> i32 {
    match request {
        Request::Nothing => -1,
        Request::Local => 3,
        Request::Absent => 2,
    }
}

/// The system properties a session needs from OTW, by name.
pub const SYSTEM_NAMES: &[&str] = &[
    "VersionNT", "VersionNT64", "WindowsBuild", "ServicePackLevel", "WindowsFolder", "WindowsVolume", "SystemFolder",
    "System64Folder", "System16Folder", "ProgramFilesFolder", "ProgramFiles64Folder", "CommonFilesFolder",
    "CommonFiles64Folder", "TempFolder", "AppDataFolder", "LocalAppDataFolder", "CommonAppDataFolder", "DesktopFolder",
    "ProgramMenuFolder", "StartMenuFolder", "StartupFolder", "PersonalFolder", "FontsFolder", "ROOTDRIVE", "Privileged",
    "AdminUser", "LogonUser", "UserSID", "ComputerName", "Intel", "ProcessorArchitecture", "VersionMsi", "UILevel",
    "WindowsTypes", "Time", "Date",
];

/// Remove an installed product by its cached package (a nested session).
pub fn uninstall(sys: &mut dyn System, code: &str, system: &[(String, String)]) -> u32 {
    let Some(package) = products::info(sys, code, "LocalPackage").filter(|p| !p.is_empty()) else {
        // Nothing cached to run: take it out of the registry.
        products::unregister(sys, code, true);
        return ERROR_SUCCESS;
    };
    let Some(db) = sys.read(&package).and_then(|bytes| Database::open(bytes).ok()) else {
        products::unregister(sys, code, true);
        return ERROR_SUCCESS;
    };
    let mut session = Session::new(db, &package, system, &[("REMOVE".into(), "ALL".into()), ("UPGRADINGPRODUCTCODE".into(), code.into())]);
    session.begin();
    loop {
        match session.step(sys) {
            Step::Next => {}
            // Nested programs' and DLLs' actions are not run on removal by
            // another product.
            Step::Custom { action, .. } => {
                let step = session.custom_done(sys, &action, 0, true);
                if let Step::Done(code) = step {
                    return code;
                }
            }
            Step::Done(result) => return result,
        }
    }
}

/// Run a whole session (no custom actions of the caller's kind are run;
/// they count as done): for tests and nested installs.
pub fn run(session: &mut Session, sys: &mut dyn System) -> u32 {
    session.begin();
    loop {
        match session.step(sys) {
            Step::Next => {}
            Step::Custom { action, .. } => {
                if let Step::Done(code) = session.custom_done(sys, &action, 0, false) {
                    return code;
                }
            }
            Step::Done(result) => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::msi::testing::{self, MemSystem};

    fn copy(name: &str, offset: u32, length: u32) -> FileCopy {
        let source = Source::Cabinet { cabinet: "#one.cab".into(), folder: 0, offset, length };
        FileCopy { dir: "C:\\App\\".into(), name: name.into(), size: length as i32, attributes: 0, version: String::new(), source }
    }

    /// #482: LibreOffice's cabinet holds its 6000 files in one folder that
    /// unpacks to 1.5 GB, more than the kernel's heap gives in one block.
    /// Each file is written once its last bytes are unpacked, before the
    /// rest of the folder is, and the folder is never held whole.
    #[test]
    fn files_are_written_as_their_folder_is_unpacked() {
        let db = Database::open(testing::package(testing::PRODUCT, "1.0", true)).unwrap();
        let mut session = Session::new(db, "C:\\pkg\\test.msi", &testing::system(), &[]);
        let mut sys = MemSystem::default();
        // Listed out of the folder's order; b spans the first two chunks,
        // empty is at the very start, c is in the last chunk.
        let group = [copy("c.txt", 9, 2), copy("b.txt", 3, 4), copy("empty.txt", 0, 0), copy("a.txt", 0, 3)];
        let mut feed = Feed::new(&group);
        assert!(feed.deliver(&mut session, &mut sys, b""));
        assert_eq!(sys.file("C:\\App\\empty.txt").map(|d| d.len()), Some(0));
        assert!(feed.deliver(&mut session, &mut sys, b"aaab"));
        assert_eq!(sys.file("C:\\App\\a.txt").map(|d| d.as_slice()), Some(&b"aaa"[..]));
        assert!(sys.file("C:\\App\\b.txt").is_none());
        // Only the file being filled is held: b's first byte.
        assert_eq!(feed.active.iter().map(|(_, data)| data.len()).sum::<usize>(), 1);
        assert!(feed.deliver(&mut session, &mut sys, b"bbbxx"));
        assert_eq!(sys.file("C:\\App\\b.txt").map(|d| d.as_slice()), Some(&b"bbbb"[..]));
        // c is complete: nothing more is wanted from the folder.
        assert!(!feed.deliver(&mut session, &mut sys, b"ccdd"));
        assert_eq!(sys.file("C:\\App\\c.txt").map(|d| d.as_slice()), Some(&b"cc"[..]));
        assert_eq!((feed.done, feed.failure), (4, None));
    }

    /// The same through InstallFiles: a package whose cabinet's files
    /// span its 32 KiB data blocks installs them whole.
    #[test]
    fn files_spanning_data_blocks_install_whole() {
        let big: Vec<u8> = (0..100_000u32).map(|n| (n * 7 % 251) as u8).collect();
        let group = [copy("big.bin", 0, big.len() as u32), copy("small.txt", big.len() as u32, 5)];
        let cabinet = testing::cabinet(&[("big.bin", &big), ("small.txt", b"small")]);
        let set = CabSet::read_owned(cabinet, |_| Err(CabError("no more".into()))).unwrap();
        let db = Database::open(testing::package(testing::PRODUCT, "1.0", true)).unwrap();
        let mut session = Session::new(db, "C:\\pkg\\test.msi", &testing::system(), &[]);
        let mut sys = MemSystem::default();
        session.unpack(&mut sys, &set, 0, &group).unwrap();
        assert!(sys.file("C:\\App\\big.bin") == Some(&big));
        assert_eq!(sys.file("C:\\App\\small.txt").map(|d| d.as_slice()), Some(&b"small"[..]));
        // The system may do other work after each block (#482): 100 KB
        // in blocks of at most 32 KiB.
        assert!(sys.breaths >= 4, "{}", sys.breaths);
        // A file the folder does not reach fails the install.
        let beyond = [copy("beyond.txt", big.len() as u32 + 5, 3)];
        assert_eq!(session.unpack(&mut sys, &set, 0, &beyond), Err(ERROR_INSTALL_FAILURE));
    }
}
