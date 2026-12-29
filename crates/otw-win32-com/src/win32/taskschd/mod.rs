//! The Task Scheduler (`CLSID_TaskScheduler`, TASKSCHD.DLL's 2.0 API):
//! `ITaskService` and the objects it gives, for 64-bit programs and
//! 32-bit ones (#73).
//!
//! Firefox's default browser agent registers a daily task with it
//! (`\Mozilla\Firefox Default Browser Agent <AUMID>`: Connect, GetFolder,
//! CreateFolder, NewTask, the definition's registration info, settings,
//! a daily trigger and an Exec action, RegisterTaskDefinition), and its
//! uninstaller enumerates the folder and deletes the task and the folder.
//!
//! Tasks are kept as Windows keeps them, as XML files on drive C:
//! ([`store`]); the session runs them at their time ([`runner`],
//! [`schedule`]). The objects here are in-process, as Windows' proxies
//! to the scheduler service are: a definition lives in the program until
//! it is registered, then in its file.
//!
//! Every object is one interface pointer (a vtable, then nothing), whose
//! vtable serves the interface and the ones it derives from (an
//! IDailyTrigger is an ITrigger). Objects live as long as the program
//! (they are few; AddRef and Release count nothing). The interfaces derive
//! from IDispatch, which is not served (no type information): scripts
//! cannot drive them, compiled programs do. 32-bit callers' methods are
//! `stdcall` and take a VARIANT by value in four stack slots; 64-bit
//! callers pass a pointer to it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod runner;
pub mod schedule;
pub mod store;
pub mod task;

use std::collections::HashMap;

use self::task::{find, number, text_of, Action, Prop, Props, TaskDef, Trigger, Ty};
use crate::win32::{unicode, winrt::guid_bytes, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
/// HRESULT_FROM_WIN32 of ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
/// ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_DIR_NOT_EMPTY,
/// ERROR_ONLY_IF_CONNECTED.
pub const NOT_FOUND: u64 = 0x8007_0002;
const PATH_NOT_FOUND: u64 = 0x8007_0003;
const ALREADY_EXISTS: u64 = 0x8007_00B7;
const ONLY_IF_CONNECTED: u64 = 0x8007_04E3;
/// SCHED_E_MISSINGNODE: a required element (an action) is not there.
const MISSING_NODE: u64 = 0x8004_1319;
/// SCHED_E_MALFORMEDXML.
const MALFORMED_XML: u64 = 0x8004_131A;
/// SCHED_S_TASK_HAS_NOT_RUN.
const HAS_NOT_RUN: u64 = 0x0004_1303;

/// CLSID_TaskScheduler.
pub const CLSID: &str = "0F87369F-A4E5-4CFC-BD3E-73E6154572DD";
const IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const IDISPATCH: &str = "00020400-0000-0000-C000-000000000046";

/// TASK_CREATE, TASK_UPDATE, TASK_DISABLE, TASK_VALIDATE_ONLY.
const VALIDATE_ONLY: u64 = 1;
const CREATE: u64 = 2;
const UPDATE: u64 = 4;
const DISABLE: u64 = 8;

/// An interface (a vtable kind). Triggers have one for each type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Face {
    Service,
    Folder,
    Folders,
    Definition,
    RegInfo,
    Triggers,
    Trigger(u32),
    Repetition,
    Actions,
    Exec,
    Settings,
    Idle,
    Network,
    Principal,
    Task,
    Tasks,
}

const FACES: [Face; 22] = [
    Face::Service,
    Face::Folder,
    Face::Folders,
    Face::Definition,
    Face::RegInfo,
    Face::Triggers,
    Face::Trigger(task::TIME),
    Face::Trigger(task::DAILY),
    Face::Trigger(task::WEEKLY),
    Face::Trigger(task::IDLE),
    Face::Trigger(task::REGISTRATION_TRIGGER),
    Face::Trigger(task::BOOT),
    Face::Trigger(task::LOGON),
    Face::Repetition,
    Face::Actions,
    Face::Exec,
    Face::Settings,
    Face::Idle,
    Face::Network,
    Face::Principal,
    Face::Task,
    Face::Tasks,
];

fn tag(face: Face) -> String {
    match face {
        Face::Trigger(kind) => format!("Trigger{kind}"),
        other => format!("{other:?}"),
    }
}

fn face_of(tag: &str) -> Option<Face> {
    FACES.iter().copied().find(|&f| self::tag(f) == tag)
}

/// IUnknown's and IDispatch's methods: (name, parameters after `this`:
/// `p` one slot, `V` a VARIANT).
const DISPATCH: [(&str, &str); 7] = [
    ("QueryInterface", "pp"),
    ("AddRef", ""),
    ("Release", ""),
    ("GetTypeInfoCount", "p"),
    ("GetTypeInfo", "ppp"),
    ("GetIDsOfNames", "ppppp"),
    ("Invoke", "pppppppp"),
];

/// get_ and put_ of each property, in order.
fn pairs(names: &[&str]) -> Vec<(String, &'static str)> {
    names.iter().flat_map(|n| [(format!("get_{n}"), "p"), (format!("put_{n}"), "p")]).collect()
}

fn listed(list: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    list.iter().map(|(n, s)| ((*n).to_owned(), *s)).collect()
}

/// A face's methods after IDispatch's, in vtable order.
fn own_methods(face: Face) -> Vec<(String, &'static str)> {
    match face {
        Face::Service => listed(&[
            ("GetFolder", "pp"),
            ("GetRunningTasks", "pp"),
            ("NewTask", "pp"),
            ("Connect", "VVVV"),
            ("get_Connected", "p"),
            ("get_TargetServer", "p"),
            ("get_ConnectedUser", "p"),
            ("get_ConnectedDomain", "p"),
            ("get_HighestVersion", "p"),
        ]),
        Face::Folder => listed(&[
            ("get_Name", "p"),
            ("get_Path", "p"),
            ("GetFolder", "pp"),
            ("GetFolders", "pp"),
            ("CreateFolder", "pVp"),
            ("DeleteFolder", "pp"),
            ("GetTask", "pp"),
            ("GetTasks", "pp"),
            ("DeleteTask", "pp"),
            ("RegisterTask", "pppVVpVp"),
            ("RegisterTaskDefinition", "pppVVpVp"),
            ("GetSecurityDescriptor", "pp"),
            ("SetSecurityDescriptor", "pp"),
        ]),
        Face::Folders | Face::Tasks => listed(&[("get_Count", "p"), ("get_Item", "Vp"), ("get__NewEnum", "p")]),
        Face::Definition => pairs(&["RegistrationInfo", "Triggers", "Settings", "Data", "Principal", "Actions", "XmlText"]),
        Face::RegInfo => {
            let mut all = pairs(&["Description", "Author", "Version", "Date", "Documentation", "XmlText", "URI"]);
            all.extend(listed(&[("get_SecurityDescriptor", "p"), ("put_SecurityDescriptor", "V")]));
            all.extend(pairs(&["Source"]));
            all
        }
        Face::Triggers => listed(&[("get_Count", "p"), ("get_Item", "pp"), ("get__NewEnum", "p"), ("Create", "pp"), ("Remove", "V"), ("Clear", "")]),
        Face::Trigger(kind) => {
            let mut all = listed(&[("get_Type", "p")]);
            all.extend(pairs(&["Id", "Repetition", "ExecutionTimeLimit", "StartBoundary", "EndBoundary", "Enabled"]));
            all.extend(pairs(match kind {
                task::TIME => &["RandomDelay"],
                task::DAILY => &["DaysInterval", "RandomDelay"],
                task::WEEKLY => &["DaysOfWeek", "WeeksInterval", "RandomDelay"],
                task::LOGON => &["Delay", "UserId"],
                task::BOOT | task::REGISTRATION_TRIGGER => &["Delay"],
                _ => &[],
            }));
            all
        }
        Face::Repetition => pairs(&["Interval", "Duration", "StopAtDurationEnd"]),
        Face::Actions => listed(&[
            ("get_Count", "p"),
            ("get_Item", "pp"),
            ("get__NewEnum", "p"),
            ("get_XmlText", "p"),
            ("put_XmlText", "p"),
            ("Create", "pp"),
            ("Remove", "V"),
            ("Clear", ""),
            ("get_Context", "p"),
            ("put_Context", "p"),
        ]),
        Face::Exec => {
            let mut all = pairs(&["Id"]);
            all.push(("get_Type".into(), "p"));
            all.extend(pairs(&["Path", "Arguments", "WorkingDirectory"]));
            all
        }
        Face::Settings => pairs(&[
            "AllowDemandStart",
            "RestartInterval",
            "RestartCount",
            "MultipleInstances",
            "StopIfGoingOnBatteries",
            "DisallowStartIfOnBatteries",
            "AllowHardTerminate",
            "StartWhenAvailable",
            "XmlText",
            "RunOnlyIfNetworkAvailable",
            "ExecutionTimeLimit",
            "Enabled",
            "DeleteExpiredTaskAfter",
            "Priority",
            "Compatibility",
            "Hidden",
            "IdleSettings",
            "RunOnlyIfIdle",
            "WakeToRun",
            "NetworkSettings",
        ]),
        Face::Idle => pairs(&["IdleDuration", "WaitTimeout", "StopOnIdleEnd", "RestartOnIdle"]),
        Face::Network => pairs(&["Name", "Id"]),
        Face::Principal => pairs(&["Id", "DisplayName", "UserId", "LogonType", "GroupId", "RunLevel"]),
        Face::Task => listed(&[
            ("get_Name", "p"),
            ("get_Path", "p"),
            ("get_State", "p"),
            ("get_Enabled", "p"),
            ("put_Enabled", "p"),
            ("Run", "Vp"),
            ("RunEx", "Vpppp"),
            ("GetInstances", "pp"),
            ("get_LastRunTime", "p"),
            ("get_LastTaskResult", "p"),
            ("get_NumberOfMissedRuns", "p"),
            ("get_NextRunTime", "p"),
            ("get_Definition", "p"),
            ("get_Xml", "p"),
            ("GetSecurityDescriptor", "pp"),
            ("SetSecurityDescriptor", "pp"),
            ("Stop", "p"),
            ("GetRunTimes", "pppp"),
        ]),
    }
}

/// A face's whole vtable.
fn methods(face: Face) -> Vec<(String, &'static str)> {
    listed(&DISPATCH).into_iter().chain(own_methods(face)).collect()
}

fn entry_name(face: Face, method: &str) -> String {
    format!("TS_{}_{method}", tag(face))
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    FACES.iter().flat_map(|&face| methods(face).into_iter().map(move |(m, _)| entry_name(face, &m))).collect()
}

/// A method's face, name and parameters, from its entry point's name.
fn parse(name: &str) -> Option<(Face, String, &'static str)> {
    let (tag, method) = name.strip_prefix("TS_")?.split_once('_')?;
    let face = face_of(tag)?;
    let spec = methods(face).into_iter().find(|(m, _)| m == method)?.1;
    Some((face, method.to_owned(), spec))
}

/// The arguments a 64-bit caller passes (`this` first): one register or
/// stack slot each.
pub fn arg_count(name: &str) -> Option<usize> {
    parse(name).map(|(_, _, spec)| 1 + spec.len())
}

/// The stack slots (4 bytes) a 32-bit caller passes (`this` first;
/// `stdcall`, the callee pops them): a VARIANT by value takes four.
pub fn arg_count32(name: &str) -> Option<usize> {
    parse(name).map(|(_, _, spec)| 1 + spec.chars().map(|c| if c == 'V' { 4 } else { 1 }).sum::<usize>())
}

/// The IIDs an interface answers to (besides IUnknown and IDispatch).
fn iids(face: Face) -> Vec<&'static str> {
    const TRIGGER: &str = "09941815-EA89-4B5B-89E0-2A773801FAC3";
    match face {
        Face::Service => vec!["2FABA4C7-4DA9-4013-9697-20CC3FD40F85"],
        Face::Folder => vec!["8CFAC062-A080-4C15-9A88-AA7C2AF80DFC"],
        Face::Folders => vec!["79184A66-8664-423F-97F1-637356A5D812"],
        Face::Definition => vec!["F5BC8FC5-536D-4F77-B852-FBC1356FDEB6"],
        Face::RegInfo => vec!["416D8B73-CB41-4EA1-805C-9BE9A5AC4A74"],
        Face::Triggers => vec!["85DF5081-1B24-4F32-878A-D9D14DF4CB77"],
        Face::Trigger(kind) => {
            let own = match kind {
                task::TIME => "B45747E0-EBA7-4276-9F29-85C5BB300006",
                task::DAILY => "126C5CD8-B288-41D5-8DBF-E491446ADC5C",
                task::WEEKLY => "5038FC98-82FF-436D-8728-A512A57C9DC1",
                task::IDLE => "D537D2B0-9FB3-4D34-9739-1FF5CE7B1EF3",
                task::REGISTRATION_TRIGGER => "4C8FEC3A-C218-4E0C-B23D-629024DB91A2",
                task::BOOT => "2A9C35DA-D357-41F4-BBC1-207AC1B1F3CB",
                task::LOGON => "72DADE38-FAE4-4B3E-BAF4-5D009AF02B1C",
                _ => TRIGGER,
            };
            vec![TRIGGER, own]
        }
        Face::Repetition => vec!["7FB9ACF1-26BE-400E-85B5-294B9C75DFD6"],
        Face::Actions => vec!["02820E19-7B98-4ED2-B2E8-FDCCCEFF619B"],
        Face::Exec => vec!["BAE54997-48B1-4CBE-9965-D6BE263EBEA4", "4C3D624D-FD6B-49A3-B9B7-09CB3CD3F047"],
        Face::Settings => vec!["8FD4711D-2D02-4C8C-87E3-EFF699DE127E"],
        Face::Idle => vec!["84594461-0053-4342-A8FD-088FABF11F32"],
        Face::Network => vec!["9F7DEA84-C30B-4245-80B6-00E9F646F1B4"],
        Face::Principal => vec!["D98D51E5-C9B4-496A-A9C1-18980261CF0F"],
        Face::Task => vec!["9C86F320-DEE3-4DD1-B972-A303F26B061E"],
        // IRegisteredTaskCollection; IRunningTaskCollection (GetRunningTasks,
        // GetInstances: always empty) has the same methods.
        Face::Tasks => vec!["86627EB4-42A7-41E4-A4D9-AC33A72F2D52", "6A67614B-6828-4FEC-AA54-6D52E8F1F2DB"],
    }
}

/// A part of a definition an object stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    RegInfo,
    Settings,
    Idle,
    Network,
    Principal,
    Triggers,
    Trigger(usize),
    Repetition(usize),
    Actions,
    Action(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Service,
    Folder(String),
    /// Folder paths, or task paths.
    List(Vec<String>),
    Definition(usize),
    Part(usize, Part),
    Task(String),
}

#[derive(Default, Debug)]
pub struct State {
    vtables: HashMap<Face, u32>,
    objects: HashMap<u32, Target>,
    faces: HashMap<u32, Face>,
    definitions: Vec<TaskDef>,
    connected: bool,
}

/// Whether `clsid` is the Task Scheduler's.
pub fn is_class(clsid: &[u8]) -> bool {
    clsid == guid_bytes(CLSID)
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: Face) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&face) {
        return table;
    }
    let names: Vec<String> = methods(face).into_iter().map(|(m, _)| entry_name(face, &m)).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(face, table);
    table
}

/// A new object: its interface pointer (0: out of memory).
fn object(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: Face, target: Target) -> u32 {
    let table = vtable(ctx, memory, face);
    let size = memory.ptr_size();
    let Some(va) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return 0 };
    let _ = memory.write_ptr(va, u64::from(table));
    let _ = memory.write_ptr(va + size, 0);
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().objects.insert(va, target);
    shared.ext.get_mut::<State>().faces.insert(va, face);
    va
}

/// The object `at` is, if it is one of OTW's (all below 4 GiB: another
/// value with the low half of one is none, #2246).
fn object_at(ctx: &ApiContext, at: u64) -> Option<Target> {
    ctx.shared.borrow().ext.get::<State>().objects.get(&u32::try_from(at).ok()?).cloned()
}

/// Hand a new object out through `out` (whole, as every pointer of the
/// program's here: a 64-bit one's may be above 4 GiB, #2246).
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, face: Face, target: Target) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let va = object(ctx, memory, face, target);
    let _ = memory.write_ptr_at(out, u64::from(va));
    if va == 0 {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// `CoCreateInstance(CLSID_TaskScheduler, NULL, ..., iid, &out)`.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    let out = u64::from(out);
    if out == 0 {
        return E_POINTER as u32;
    }
    let known = [IUNKNOWN, IDISPATCH].iter().chain(iids(Face::Service).iter()).any(|g| iid == guid_bytes(g));
    if !known {
        let _ = memory.write_ptr_at(out, 0);
        return E_NOINTERFACE as u32;
    }
    give(ctx, memory, out, Face::Service, Target::Service) as u32
}

/// A string from the program (a BSTR or a plain wide string).
fn text(memory: &mut dyn GuestMemory, va: u64) -> Option<String> {
    (va != 0).then(|| String::from_utf16_lossy(&unicode::read_wstr_at(memory, va)))
}

/// A BSTR for the program to free (SysFreeString).
fn bstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = units.len() as u32 * 2;
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(bytes + 6) else { return 0 };
    let _ = memory.write_u32(block, bytes);
    unicode::write_wide(memory, block + 4, &units, true);
    block + 4
}

fn put_bstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, value: Option<&str>) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let va = value.map_or(0, |v| bstr(ctx, memory, v));
    let _ = memory.write_ptr_at(out, u64::from(va));
    S_OK
}

/// A VARIANT's type and value (VT_EMPTY: 0).
#[derive(Clone, Copy, Debug, Default)]
struct Variant {
    vt: u16,
    value: u64,
}

impl Variant {
    /// A string in it (VT_BSTR), if any.
    fn text(self, memory: &mut dyn GuestMemory) -> Option<String> {
        (self.vt == 8).then(|| text(memory, self.value)).flatten().filter(|t| !t.is_empty())
    }

    /// A number in it (VT_I2, I4, INT, UI4...), if any.
    fn number(self) -> Option<i64> {
        Some(match self.vt {
            2 => self.value as u16 as i16 as i64,
            3 | 22 => self.value as u32 as i32 as i64,
            16 => self.value as u8 as i8 as i64,
            17 => self.value as u8 as i64,
            18 => self.value as u16 as i64,
            19 | 23 => self.value as u32 as i64,
            20 | 21 => self.value as i64,
            _ => return None,
        })
    }
}

/// A method's arguments after `this`: slots, and VARIANTs read from the
/// stack (32-bit) or through their pointer (64-bit).
struct Args {
    slots: Vec<u64>,
    variants: Vec<Variant>,
}

fn arguments(memory: &mut dyn GuestMemory, spec: &str, a: &[u64]) -> Args {
    let x64 = memory.ptr_size() == 8;
    let mut at = 1;
    let mut slots = Vec::new();
    let mut variants = Vec::new();
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    for c in spec.chars() {
        if c == 'V' {
            let variant = if x64 {
                let pointer = arg(at);
                at += 1;
                if pointer == 0 {
                    Variant::default()
                } else {
                    let vt = memory.read_bytes_at(pointer, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                    Variant { vt, value: memory.read_u64_at(pointer + 8).unwrap_or(0) }
                }
            } else {
                let variant = Variant { vt: arg(at) as u16, value: (arg(at + 2) & 0xFFFF_FFFF) | (arg(at + 3) << 32) };
                at += 4;
                variant
            };
            slots.push(0);
            variants.push(variant);
        } else {
            slots.push(arg(at));
            variants.push(Variant::default());
            at += 1;
        }
    }
    Args { slots, variants }
}

/// The properties an object's part holds, their specs, and the prefix of
/// its names among them.
fn part_props(part: Part, def: &mut TaskDef) -> Option<(&mut Props, Vec<Prop>, &'static str)> {
    Some(match part {
        Part::RegInfo => (&mut def.registration, task::REGISTRATION.to_vec(), ""),
        Part::Settings => (&mut def.settings, task::SETTINGS.to_vec(), ""),
        Part::Idle => (&mut def.settings, task::SETTINGS.to_vec(), "IdleSettings."),
        Part::Network => (&mut def.settings, task::SETTINGS.to_vec(), "NetworkSettings."),
        Part::Principal => (&mut def.principal, task::PRINCIPAL.to_vec(), ""),
        Part::Trigger(i) => {
            let trigger = def.triggers.get_mut(i)?;
            let specs = task::trigger_props(trigger.kind);
            (&mut trigger.props, specs, "")
        }
        Part::Repetition(i) => {
            let trigger = def.triggers.get_mut(i)?;
            let specs = task::trigger_props(trigger.kind);
            (&mut trigger.props, specs, "Repetition.")
        }
        Part::Action(i) => (&mut def.actions.get_mut(i)?.props, task::ACTION.to_vec(), ""),
        Part::Triggers | Part::Actions => return None,
    })
}

/// get_X of a property: its value written to `out` as its type asks.
fn get_property(ctx: &ApiContext, memory: &mut dyn GuestMemory, props: &Props, spec: &Prop, out: u64) -> u64 {
    if out == 0 {
        return E_POINTER;
    }
    let value = props.value(spec);
    match spec.ty {
        Ty::Text => return put_bstr(ctx, memory, out, value.as_deref()),
        Ty::Bool => {
            let on = value.as_deref().is_some_and(|v| v == "true" || v == "1");
            let _ = memory.write_bytes_at(out, &(if on { 0xFFFFu16 } else { 0 }).to_le_bytes());
        }
        Ty::Short => {
            let n = value.map_or(0, |v| number(spec, &v));
            let _ = memory.write_bytes_at(out, &(n as i16).to_le_bytes());
        }
        Ty::Long | Ty::Enum(_) => {
            let n = value.map_or(0, |v| number(spec, &v));
            let _ = memory.write_u32_at(out, n as i32 as u32);
        }
    }
    S_OK
}

/// put_X of a property.
fn put_property(memory: &mut dyn GuestMemory, props: &mut Props, spec: &Prop, value: u64) {
    let text = match spec.ty {
        Ty::Text => text(memory, value).filter(|t| !t.is_empty()),
        Ty::Bool => Some(text_of(spec, i64::from(value as u16 != 0))),
        Ty::Short => Some(text_of(spec, i64::from(value as u16 as i16))),
        Ty::Long | Ty::Enum(_) => Some(text_of(spec, i64::from(value as u32 as i32))),
    };
    props.set(spec.name, text);
}

/// The caller's user, as a principal names it (its SID).
fn caller_sid(ctx: &ApiContext) -> String {
    ctx.shared.borrow().token.user.sid.to_string()
}

fn now() -> i64 {
    crate::win32::clock::now_secs()
}

/// A name for a task registered without one: a GUID, as Windows gives.
fn new_name() -> String {
    let seed = crate::win32::clock::now_us() as u64;
    let mix = |x: u64| x.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) ^ x;
    let (a, b) = (mix(seed), mix(seed ^ 0xA5A5_A5A5));
    format!("{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}", a as u32, (a >> 32) as u16, (a >> 48) as u16 & 0xFFF, (b as u16 & 0x3FFF) | 0x8000, b >> 16 & 0xFFFF_FFFF_FFFF)
}

/// Register `def` as `name` in `folder` (RegisterTask[Definition]).
#[allow(clippy::too_many_arguments)]
fn register(ctx: &ApiContext, memory: &mut dyn GuestMemory, folder: &str, name: Option<String>, mut def: TaskDef, flags: u64, user: Option<String>, logon: u64, out: u64) -> u64 {
    let name = name.unwrap_or_else(new_name);
    let Some(path) = store::join(folder, &name) else { return E_INVALIDARG };
    let parent = store::parts(&path).map(|p| store::normal(&p[..p.len().saturating_sub(1)])).unwrap_or_default();
    if store::parts(&path).is_none_or(|p| p.is_empty()) {
        return E_INVALIDARG;
    }
    if !store::folder_exists(&parent) {
        return PATH_NOT_FOUND;
    }
    let exists = store::task_exists(&path);
    if exists && flags & UPDATE == 0 {
        return ALREADY_EXISTS;
    }
    if !exists && flags & CREATE == 0 && flags & UPDATE != 0 {
        return NOT_FOUND;
    }
    if def.actions.is_empty() {
        return MISSING_NODE;
    }
    // Who it runs as: the user given, else the one registering it.
    let logon_spec = find(task::PRINCIPAL, "LogonType").expect("LogonType");
    if logon != 0 {
        def.principal.set("LogonType", Some(text_of(&logon_spec, logon as i64)));
    }
    match user {
        Some(user) => def.principal.set("UserId", Some(user)),
        None if def.principal.get("UserId").is_none() && def.principal.get("GroupId").is_none() => {
            def.principal.set("UserId", Some(caller_sid(ctx)));
        }
        None => {}
    }
    if flags & DISABLE != 0 {
        def.settings.set("Enabled", Some("false".into()));
    }
    if flags & VALIDATE_ONLY != 0 {
        return S_OK;
    }
    if !store::write(&path, &def, now()) {
        return 0x8007_0005; // E_ACCESSDENIED
    }
    if def.triggers.iter().any(|t| t.kind == task::REGISTRATION_TRIGGER && t.enabled()) {
        runner::request(&path);
    }
    if out == 0 {
        return S_OK;
    }
    give(ctx, memory, out, Face::Task, Target::Task(path))
}

fn definition(ctx: &ApiContext, def: TaskDef) -> usize {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().definitions.push(def);
    shared.ext.get_mut::<State>().definitions.len() - 1
}

/// A 1-based index or a name, as collections take them.
fn item(memory: &mut dyn GuestMemory, items: &[String], index: Variant) -> Option<String> {
    if let Some(n) = index.number() {
        return items.get(usize::try_from(n).ok()?.checked_sub(1)?).cloned();
    }
    let name = index.text(memory)?;
    items.iter().find(|i| i.rsplit('\\').next().is_some_and(|last| last.eq_ignore_ascii_case(&name)) || i.eq_ignore_ascii_case(&name)).cloned()
}

/// A DATE (days since 1899-12-30, local time) of a Unix time.
fn ole_date(unix: i64) -> f64 {
    let zone = crate::win32::clock::zone::current();
    let local = crate::win32::clock::zone::to_local_us(&zone, unix * 1_000_000) as f64 / 1_000_000.0;
    local / 86_400.0 + 25_569.0
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let (face, method, spec) = parse(name)?;
    let count = if memory.ptr_size() == 8 { 1 + spec.len() } else { arg_count32(name)? };
    let this = a.first().copied().unwrap_or(0);
    let args = arguments(memory, spec, a);
    let p = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    let q = p;
    let target = object_at(ctx, this);
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[taskschd] {face:?}.{method}");
    }
    let Some(target) = target else {
        return Some(ApiOutcome::wide(E_INVALIDARG, count));
    };
    let value = match method.as_str() {
        "QueryInterface" => {
            let wanted = memory.read_bytes_at(q(0), 16).unwrap_or_default();
            if q(1) == 0 {
                E_POINTER
            } else if [IUNKNOWN, IDISPATCH].iter().chain(iids(face).iter()).any(|g| wanted == guid_bytes(g)) {
                let _ = memory.write_ptr_at(q(1), this);
                S_OK
            } else {
                let _ = memory.write_ptr_at(q(1), 0);
                E_NOINTERFACE
            }
        }
        "AddRef" | "Release" => 1,
        "GetTypeInfoCount" => {
            if q(0) != 0 {
                let _ = memory.write_u32_at(q(0), 0);
            }
            S_OK
        }
        "GetTypeInfo" | "GetIDsOfNames" | "Invoke" => E_NOTIMPL,
        _ => match target {
            Target::Service => service(ctx, memory, &method, &args),
            Target::Folder(path) => folder(ctx, memory, &path, &method, &args),
            Target::List(items) => list(ctx, memory, face, &items, &method, &args),
            Target::Definition(index) => definition_call(ctx, memory, index, &method, &args),
            Target::Part(index, part) => part_call(ctx, memory, index, part, &method, &args),
            Target::Task(path) => registered(ctx, memory, &path, &method, &args),
        },
    };
    Some(ApiOutcome::wide(value, count))
}

fn service(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, args: &Args) -> u64 {
    let q = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    let connected = ctx.shared.borrow().ext.get::<State>().connected;
    match method {
        // (server, user, domain, password): this machine only.
        "Connect" => {
            ctx.shared.borrow_mut().ext.get_mut::<State>().connected = true;
            S_OK
        }
        "get_Connected" => {
            let _ = memory.write_bytes_at(q(0), &(if connected { 0xFFFFu16 } else { 0 }).to_le_bytes());
            S_OK
        }
        "get_TargetServer" | "get_ConnectedDomain" => put_bstr(ctx, memory, q(0), Some(crate::win32::security::token::COMPUTER)),
        "get_ConnectedUser" => {
            let user = ctx.shared.borrow().token.user.name.clone();
            put_bstr(ctx, memory, q(0), Some(&user))
        }
        // Task Scheduler 1.6 (Windows 10).
        "get_HighestVersion" => {
            let _ = memory.write_u32_at(q(0), 0x0001_0006);
            S_OK
        }
        _ if !connected => ONLY_IF_CONNECTED,
        "GetFolder" => {
            let path = text(memory, q(0)).unwrap_or_default();
            match store::join("\\", &path) {
                Some(path) if store::folder_exists(&path) => give(ctx, memory, q(1), Face::Folder, Target::Folder(path)),
                Some(_) => NOT_FOUND,
                None => E_INVALIDARG,
            }
        }
        "NewTask" => {
            let index = definition(ctx, TaskDef::default());
            give(ctx, memory, q(1), Face::Definition, Target::Definition(index))
        }
        // (flags, &collection): none is running now.
        "GetRunningTasks" => give(ctx, memory, q(1), Face::Tasks, Target::List(Vec::new())),
        _ => E_NOTIMPL,
    }
}

const SECURITY: &str = "D:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;AU)";

fn folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, method: &str, args: &Args) -> u64 {
    let p = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    let q = p;
    let named = |memory: &mut dyn GuestMemory, i: usize| text(memory, q(i)).and_then(|t| store::join(path, &t));
    match method {
        "get_Name" => {
            let name = store::parts(path).and_then(|p| p.last().cloned()).unwrap_or_else(|| "\\".into());
            put_bstr(ctx, memory, q(0), Some(&name))
        }
        "get_Path" => put_bstr(ctx, memory, q(0), Some(path)),
        "GetFolder" => match named(memory, 0) {
            Some(found) if store::folder_exists(&found) => give(ctx, memory, q(1), Face::Folder, Target::Folder(found)),
            Some(_) => NOT_FOUND,
            None => E_INVALIDARG,
        },
        // (flags, &collection)
        "GetFolders" => {
            let folders = store::folders(path).iter().filter_map(|n| store::join(path, n)).collect();
            give(ctx, memory, q(1), Face::Folders, Target::List(folders))
        }
        // (name, security descriptor, &folder): an existing one is an
        // error, and `folder` is then left alone (Firefox relies on it).
        "CreateFolder" => match named(memory, 0) {
            Some(new) if store::parts(&new).is_some_and(|p| !p.is_empty()) => {
                if store::folder_exists(&new) {
                    return ALREADY_EXISTS;
                }
                if !store::create_folder(&new) {
                    return 0x8007_0005;
                }
                if q(2) == 0 {
                    S_OK
                } else {
                    give(ctx, memory, q(2), Face::Folder, Target::Folder(new))
                }
            }
            _ => E_INVALIDARG,
        },
        "DeleteFolder" => match named(memory, 0) {
            Some(gone) => match store::delete_folder(&gone) {
                Ok(()) => S_OK,
                Err(code) => 0x8007_0000 | u64::from(code),
            },
            None => E_INVALIDARG,
        },
        "GetTask" => match named(memory, 0) {
            Some(found) if store::task_exists(&found) => give(ctx, memory, q(1), Face::Task, Target::Task(found)),
            Some(_) => NOT_FOUND,
            None => E_INVALIDARG,
        },
        // (flags, &collection): TASK_ENUM_HIDDEN (1) lists hidden ones too.
        "GetTasks" => {
            let hidden = p(0) & 1 != 0;
            let tasks = store::tasks(path)
                .iter()
                .filter_map(|n| store::join(path, n))
                .filter(|t| hidden || store::read(t).is_none_or(|d| d.setting("Hidden").as_deref() != Some("true")))
                .collect();
            give(ctx, memory, q(1), Face::Tasks, Target::List(tasks))
        }
        "DeleteTask" => match named(memory, 0) {
            Some(gone) if store::delete(&gone) => S_OK,
            Some(_) => NOT_FOUND,
            None => E_INVALIDARG,
        },
        // (path, xml or definition, flags, user, password, logon type,
        // security descriptor, &task)
        "RegisterTask" | "RegisterTaskDefinition" => {
            let def = if method == "RegisterTask" {
                let Some(xml) = text(memory, q(1)) else { return E_INVALIDARG };
                match task::from_xml(xml.as_bytes()) {
                    Some(def) => def,
                    None => return MALFORMED_XML,
                }
            } else {
                let source = object_at(ctx, q(1));
                let Some(Target::Definition(index)) = source else { return E_INVALIDARG };
                ctx.shared.borrow().ext.get::<State>().definitions[index].clone()
            };
            let name = text(memory, q(0)).filter(|t| !t.is_empty());
            let user = args.variants[3].text(memory);
            register(ctx, memory, path, name, def, p(2), user, p(5), q(7))
        }
        "GetSecurityDescriptor" => put_bstr(ctx, memory, q(1), Some(SECURITY)),
        "SetSecurityDescriptor" => S_OK,
        _ => E_NOTIMPL,
    }
}

fn list(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: Face, items: &[String], method: &str, args: &Args) -> u64 {
    let q = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    match method {
        "get_Count" => {
            let _ = memory.write_u32_at(q(0), items.len() as u32);
            S_OK
        }
        "get_Item" => match item(memory, items, args.variants[0]) {
            Some(found) if face == Face::Folders => give(ctx, memory, q(1), Face::Folder, Target::Folder(found)),
            Some(found) => give(ctx, memory, q(1), Face::Task, Target::Task(found)),
            None => E_INVALIDARG,
        },
        _ => E_NOTIMPL,
    }
}

fn definition_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: usize, method: &str, args: &Args) -> u64 {
    let q = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    let parts = [
        ("RegistrationInfo", Face::RegInfo, Part::RegInfo),
        ("Triggers", Face::Triggers, Part::Triggers),
        ("Settings", Face::Settings, Part::Settings),
        ("Principal", Face::Principal, Part::Principal),
        ("Actions", Face::Actions, Part::Actions),
    ];
    if let Some(name) = method.strip_prefix("get_") {
        if let Some(&(_, face, part)) = parts.iter().find(|(n, ..)| *n == name) {
            return give(ctx, memory, q(0), face, Target::Part(index, part));
        }
    }
    if let Some(name) = method.strip_prefix("put_") {
        if let Some(&(_, _, part)) = parts.iter().find(|(n, ..)| *n == name) {
            // Another definition's part: copied in.
            let source = object_at(ctx, q(0));
            let Some(Target::Part(from, from_part)) = source else { return E_INVALIDARG };
            if from_part != part {
                return E_INVALIDARG;
            }
            let mut shared = ctx.shared.borrow_mut();
            let copy = shared.ext.get_mut::<State>().definitions[from].clone();
            let def = &mut shared.ext.get_mut::<State>().definitions[index];
            match part {
                Part::RegInfo => def.registration = copy.registration,
                Part::Triggers => def.triggers = copy.triggers,
                Part::Settings => def.settings = copy.settings,
                Part::Principal => def.principal = copy.principal,
                _ => {
                    def.actions = copy.actions;
                    def.actions_context = copy.actions_context;
                }
            }
            return S_OK;
        }
    }
    match method {
        "get_Data" => {
            let data = ctx.shared.borrow().ext.get::<State>().definitions[index].data.clone();
            put_bstr(ctx, memory, q(0), data.as_deref())
        }
        "put_Data" => {
            let data = text(memory, q(0)).filter(|t| !t.is_empty());
            ctx.shared.borrow_mut().ext.get_mut::<State>().definitions[index].data = data;
            S_OK
        }
        "get_XmlText" => {
            let xml = task::to_xml(&ctx.shared.borrow().ext.get::<State>().definitions[index]);
            put_bstr(ctx, memory, q(0), Some(&xml))
        }
        "put_XmlText" => match text(memory, q(0)).and_then(|t| task::from_xml(t.as_bytes())) {
            Some(def) => {
                ctx.shared.borrow_mut().ext.get_mut::<State>().definitions[index] = def;
                S_OK
            }
            None => MALFORMED_XML,
        },
        _ => E_NOTIMPL,
    }
}

fn part_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: usize, part: Part, method: &str, args: &Args) -> u64 {
    let p = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    let q = p;
    // The collections.
    match (part, method) {
        (Part::Triggers | Part::Actions, "get_Count") => {
            let shared = ctx.shared.borrow();
            let def = &shared.ext.get::<State>().definitions[index];
            let n = if part == Part::Triggers { def.triggers.len() } else { def.actions.len() };
            drop(shared);
            let _ = memory.write_u32_at(q(0), n as u32);
            return S_OK;
        }
        // (1-based index, &item)
        (Part::Triggers, "get_Item") => {
            let kind = usize::try_from(p(0) as u32 as i32).ok().and_then(|n| n.checked_sub(1)).and_then(|i| {
                let shared = ctx.shared.borrow();
                shared.ext.get::<State>().definitions[index].triggers.get(i).map(|t| (i, t.kind))
            });
            return match kind {
                Some((i, kind)) => give(ctx, memory, q(1), Face::Trigger(kind), Target::Part(index, Part::Trigger(i))),
                None => E_INVALIDARG,
            };
        }
        (Part::Actions, "get_Item") => {
            let i = usize::try_from(p(0) as u32 as i32).ok().and_then(|n| n.checked_sub(1));
            let there = i.filter(|&i| i < ctx.shared.borrow().ext.get::<State>().definitions[index].actions.len());
            return match there {
                Some(i) => give(ctx, memory, q(1), Face::Exec, Target::Part(index, Part::Action(i))),
                None => E_INVALIDARG,
            };
        }
        // (type, &trigger)
        (Part::Triggers, "Create") => {
            let kind = p(0) as u32;
            if task::trigger_kind(kind).is_none() {
                return E_NOTIMPL;
            }
            let i = {
                let mut shared = ctx.shared.borrow_mut();
                let triggers = &mut shared.ext.get_mut::<State>().definitions[index].triggers;
                triggers.push(Trigger { kind, props: Props::default() });
                triggers.len() - 1
            };
            return give(ctx, memory, q(1), Face::Trigger(kind), Target::Part(index, Part::Trigger(i)));
        }
        // (TASK_ACTION_EXEC, &action): the one kind served.
        (Part::Actions, "Create") => {
            if p(0) != 0 {
                return E_NOTIMPL;
            }
            let i = {
                let mut shared = ctx.shared.borrow_mut();
                let actions = &mut shared.ext.get_mut::<State>().definitions[index].actions;
                actions.push(Action::default());
                actions.len() - 1
            };
            return give(ctx, memory, q(1), Face::Exec, Target::Part(index, Part::Action(i)));
        }
        (Part::Triggers | Part::Actions, "Remove") => {
            let Some(i) = args.variants[0].number().and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_sub(1)) else {
                return E_INVALIDARG;
            };
            let mut shared = ctx.shared.borrow_mut();
            let def = &mut shared.ext.get_mut::<State>().definitions[index];
            let len = if part == Part::Triggers { def.triggers.len() } else { def.actions.len() };
            if i >= len {
                return E_INVALIDARG;
            }
            if part == Part::Triggers {
                def.triggers.remove(i);
            } else {
                def.actions.remove(i);
            }
            return S_OK;
        }
        (Part::Triggers | Part::Actions, "Clear") => {
            let mut shared = ctx.shared.borrow_mut();
            let def = &mut shared.ext.get_mut::<State>().definitions[index];
            if part == Part::Triggers {
                def.triggers.clear();
            } else {
                def.actions.clear();
            }
            return S_OK;
        }
        (Part::Actions, "get_Context") => {
            let context = ctx.shared.borrow().ext.get::<State>().definitions[index].actions_context.clone();
            return put_bstr(ctx, memory, q(0), context.as_deref());
        }
        (Part::Actions, "put_Context") => {
            let context = text(memory, q(0)).filter(|t| !t.is_empty());
            ctx.shared.borrow_mut().ext.get_mut::<State>().definitions[index].actions_context = context;
            return S_OK;
        }
        (Part::Trigger(i), "get_Type") => {
            let kind = ctx.shared.borrow().ext.get::<State>().definitions[index].triggers.get(i).map_or(0, |t| t.kind);
            let _ = memory.write_u32_at(q(0), kind);
            return S_OK;
        }
        (Part::Action(_), "get_Type") => {
            let _ = memory.write_u32_at(q(0), 0); // TASK_ACTION_EXEC
            return S_OK;
        }
        (Part::Trigger(i), "get_Repetition") => return give(ctx, memory, q(0), Face::Repetition, Target::Part(index, Part::Repetition(i))),
        (Part::Settings, "get_IdleSettings") => return give(ctx, memory, q(0), Face::Idle, Target::Part(index, Part::Idle)),
        (Part::Settings, "get_NetworkSettings") => return give(ctx, memory, q(0), Face::Network, Target::Part(index, Part::Network)),
        // Another object's settings copied in.
        (Part::Trigger(_), "put_Repetition") | (Part::Settings, "put_IdleSettings" | "put_NetworkSettings") => {
            let prefix = match method {
                "put_Repetition" => "Repetition.",
                "put_IdleSettings" => "IdleSettings.",
                _ => "NetworkSettings.",
            };
            let source = object_at(ctx, q(0));
            let Some(Target::Part(from, from_part)) = source else { return E_INVALIDARG };
            let mut shared = ctx.shared.borrow_mut();
            let mut copy = shared.ext.get_mut::<State>().definitions[from].clone();
            let values: Vec<(String, String)> = match part_props(from_part, &mut copy) {
                Some((props, ..)) => props.0.iter().filter(|(n, _)| n.starts_with(prefix)).cloned().collect(),
                None => return E_INVALIDARG,
            };
            let Some((props, ..)) = part_props(part, &mut shared.ext.get_mut::<State>().definitions[index]) else { return E_INVALIDARG };
            props.0.retain(|(n, _)| !n.starts_with(prefix));
            props.0.extend(values);
            return S_OK;
        }
        (Part::RegInfo, "get_SecurityDescriptor") => {
            // An empty VARIANT.
            let _ = memory.write_bytes_at(q(0), &[0u8; 16]);
            return S_OK;
        }
        (Part::RegInfo, "put_SecurityDescriptor") => return S_OK,
        (_, "get_XmlText" | "put_XmlText") => return E_NOTIMPL,
        _ => {}
    }
    // A property.
    let (getting, name) = match (method.strip_prefix("get_"), method.strip_prefix("put_")) {
        (Some(name), _) => (true, name),
        (_, Some(name)) => (false, name),
        _ => return E_NOTIMPL,
    };
    let mut shared = ctx.shared.borrow_mut();
    let Some(def) = shared.ext.get_mut::<State>().definitions.get_mut(index) else { return E_INVALIDARG };
    let Some((props, specs, prefix)) = part_props(part, def) else { return E_NOTIMPL };
    let Some(spec) = find(&specs, &format!("{prefix}{name}")) else { return E_NOTIMPL };
    if getting {
        let props = props.clone();
        drop(shared);
        get_property(ctx, memory, &props, &spec, q(0))
    } else {
        let mut props_copy = props.clone();
        drop(shared);
        put_property(memory, &mut props_copy, &spec, p(0));
        let mut shared = ctx.shared.borrow_mut();
        if let Some((props, ..)) = part_props(part, &mut shared.ext.get_mut::<State>().definitions[index]) {
            *props = props_copy;
        }
        S_OK
    }
}

fn registered(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &str, method: &str, args: &Args) -> u64 {
    let p = |i: usize| args.slots.get(i).copied().unwrap_or(0);
    let q = p;
    let Some(def) = store::read(path) else { return NOT_FOUND };
    match method {
        "get_Name" => {
            let name = store::parts(path).and_then(|p| p.last().cloned()).unwrap_or_default();
            put_bstr(ctx, memory, q(0), Some(&name))
        }
        "get_Path" => put_bstr(ctx, memory, q(0), Some(path)),
        // TASK_STATE_READY 3, TASK_STATE_DISABLED 1.
        "get_State" => {
            let _ = memory.write_u32_at(q(0), if def.enabled() { 3 } else { 1 });
            S_OK
        }
        "get_Enabled" => {
            let _ = memory.write_bytes_at(q(0), &(if def.enabled() { 0xFFFFu16 } else { 0 }).to_le_bytes());
            S_OK
        }
        "put_Enabled" => {
            let mut def = def;
            def.settings.set("Enabled", Some(String::from(if p(0) as u16 != 0 { "true" } else { "false" })));
            if store::rewrite(path, &def) {
                S_OK
            } else {
                0x8007_0005
            }
        }
        // (parameters, &running task): the session starts it.
        "Run" | "RunEx" => {
            runner::request(path);
            let out = if method == "Run" { q(1) } else { q(4) };
            if out != 0 {
                let _ = memory.write_ptr_at(out, 0);
            }
            S_OK
        }
        "GetInstances" => give(ctx, memory, q(1), Face::Tasks, Target::List(Vec::new())),
        "get_LastRunTime" => match store::last_run(path) {
            Some(at) => {
                let _ = memory.write_u64_at(q(0), ole_date(at).to_bits());
                S_OK
            }
            None => {
                let _ = memory.write_u64_at(q(0), 0);
                HAS_NOT_RUN
            }
        },
        "get_LastTaskResult" => {
            let _ = memory.write_u32_at(q(0), if store::last_run(path).is_some() { 0 } else { HAS_NOT_RUN as u32 });
            S_OK
        }
        "get_NumberOfMissedRuns" => {
            let _ = memory.write_u32_at(q(0), 0);
            S_OK
        }
        "get_NextRunTime" => {
            let _ = memory.write_u64_at(q(0), 0);
            S_OK
        }
        "get_Definition" => {
            let index = definition(ctx, def);
            give(ctx, memory, q(0), Face::Definition, Target::Definition(index))
        }
        "get_Xml" => {
            let xml = store::read_xml(path).map(|b| crate::win32::xml::decode(&b)).unwrap_or_default();
            put_bstr(ctx, memory, q(0), Some(&xml))
        }
        "GetSecurityDescriptor" => put_bstr(ctx, memory, q(1), Some(SECURITY)),
        "SetSecurityDescriptor" | "Stop" => S_OK,
        // (start, end, &count, &times): none listed.
        "GetRunTimes" => {
            if q(2) != 0 {
                let _ = memory.write_u32_at(q(2), 0);
            }
            if q(3) != 0 {
                let _ = memory.write_ptr_at(q(3), 0);
            }
            S_FALSE
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod tests;
