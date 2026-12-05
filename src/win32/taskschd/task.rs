//! A task's definition, as the Task Scheduler's objects fill it in and as
//! Windows keeps it on disk: the task XML of
//! `C:\Windows\System32\Tasks\<folder>\<name>` (schema
//! `http://schemas.microsoft.com/windows/2004/02/mit/task`).
//!
//! Each part (the registration info, the settings, the principal, a
//! trigger, an action) is a set of properties named as the COM interfaces
//! name them (`Description`, `DaysInterval`, `Repetition.Interval`), each
//! held in its XML text form (`true`, `1`, `PT1H`, `IgnoreNew`). Only what
//! was set (or read from a file) is held and written; the rest reads as
//! Windows' default.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::xml::{self, Document, Kind as NodeKind};

/// How a property's value goes over COM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    /// A BSTR.
    Text,
    /// A VARIANT_BOOL (16 bits; -1 true).
    Bool,
    /// A 16-bit number (`short`).
    Short,
    /// A 32-bit number (`long`, `int`, an enum).
    Long,
    /// An enum held in the XML by name: the names in order of value
    /// (empty: no name for that value).
    Enum(&'static [&'static str]),
}

/// A property: its COM name, type, default (XML text; empty: none) and
/// where it is in the part's XML (`a/b` an element path, `@id` an
/// attribute; empty: not written).
#[derive(Clone, Copy, Debug)]
pub struct Prop {
    pub name: &'static str,
    pub ty: Ty,
    pub default: &'static str,
    pub xml: &'static str,
}

const fn p(name: &'static str, ty: Ty, default: &'static str, xml: &'static str) -> Prop {
    Prop { name, ty, default, xml }
}

const MULTIPLE_INSTANCES: &[&str] = &["Parallel", "Queue", "IgnoreNew", "StopExisting"];
const LOGON_TYPES: &[&str] = &["", "Password", "S4U", "InteractiveToken", "Group", "ServiceAccount", "InteractiveTokenOrPassword"];
const RUN_LEVELS: &[&str] = &["LeastPrivilege", "HighestAvailable"];

pub const REGISTRATION: &[Prop] = &[
    p("URI", Ty::Text, "", "URI"),
    p("Source", Ty::Text, "", "Source"),
    p("Date", Ty::Text, "", "Date"),
    p("Author", Ty::Text, "", "Author"),
    p("Version", Ty::Text, "", "Version"),
    p("Description", Ty::Text, "", "Description"),
    p("Documentation", Ty::Text, "", "Documentation"),
];

pub const SETTINGS: &[Prop] = &[
    p("AllowDemandStart", Ty::Bool, "true", "AllowStartOnDemand"),
    p("RestartInterval", Ty::Text, "", "RestartOnFailure/Interval"),
    p("RestartCount", Ty::Long, "0", "RestartOnFailure/Count"),
    p("MultipleInstances", Ty::Enum(MULTIPLE_INSTANCES), "IgnoreNew", "MultipleInstancesPolicy"),
    p("DisallowStartIfOnBatteries", Ty::Bool, "true", "DisallowStartIfOnBatteries"),
    p("StopIfGoingOnBatteries", Ty::Bool, "true", "StopIfGoingOnBatteries"),
    p("AllowHardTerminate", Ty::Bool, "true", "AllowHardTerminate"),
    p("StartWhenAvailable", Ty::Bool, "false", "StartWhenAvailable"),
    p("RunOnlyIfNetworkAvailable", Ty::Bool, "false", "RunOnlyIfNetworkAvailable"),
    p("IdleSettings.IdleDuration", Ty::Text, "PT10M", "IdleSettings/Duration"),
    p("IdleSettings.WaitTimeout", Ty::Text, "PT1H", "IdleSettings/WaitTimeout"),
    p("IdleSettings.StopOnIdleEnd", Ty::Bool, "true", "IdleSettings/StopOnIdleEnd"),
    p("IdleSettings.RestartOnIdle", Ty::Bool, "false", "IdleSettings/RestartOnIdle"),
    p("NetworkSettings.Name", Ty::Text, "", "NetworkSettings/Name"),
    p("NetworkSettings.Id", Ty::Text, "", "NetworkSettings/Id"),
    p("Enabled", Ty::Bool, "true", "Enabled"),
    p("Hidden", Ty::Bool, "false", "Hidden"),
    p("RunOnlyIfIdle", Ty::Bool, "false", "RunOnlyIfIdle"),
    p("WakeToRun", Ty::Bool, "false", "WakeToRun"),
    p("ExecutionTimeLimit", Ty::Text, "PT72H", "ExecutionTimeLimit"),
    p("DeleteExpiredTaskAfter", Ty::Text, "", "DeleteExpiredTaskAfter"),
    p("Priority", Ty::Long, "7", "Priority"),
    // The task's version attribute (TASK_COMPATIBILITY_V2: 1.2).
    p("Compatibility", Ty::Long, "2", ""),
];

pub const PRINCIPAL: &[Prop] = &[
    p("Id", Ty::Text, "Author", "@id"),
    p("UserId", Ty::Text, "", "UserId"),
    p("LogonType", Ty::Enum(LOGON_TYPES), "", "LogonType"),
    p("GroupId", Ty::Text, "", "GroupId"),
    p("DisplayName", Ty::Text, "", "DisplayName"),
    p("RunLevel", Ty::Enum(RUN_LEVELS), "LeastPrivilege", "RunLevel"),
];

pub const ACTION: &[Prop] = &[
    p("Id", Ty::Text, "", "@id"),
    p("Path", Ty::Text, "", "Command"),
    p("Arguments", Ty::Text, "", "Arguments"),
    p("WorkingDirectory", Ty::Text, "", "WorkingDirectory"),
];

const TRIGGER_BASE: &[Prop] = &[
    p("Id", Ty::Text, "", "@id"),
    p("Repetition.Interval", Ty::Text, "", "Repetition/Interval"),
    p("Repetition.Duration", Ty::Text, "", "Repetition/Duration"),
    p("Repetition.StopAtDurationEnd", Ty::Bool, "false", "Repetition/StopAtDurationEnd"),
    p("StartBoundary", Ty::Text, "", "StartBoundary"),
    p("EndBoundary", Ty::Text, "", "EndBoundary"),
    p("ExecutionTimeLimit", Ty::Text, "", "ExecutionTimeLimit"),
    p("Enabled", Ty::Bool, "true", "Enabled"),
];

/// TASK_TRIGGER_TYPE2 values served.
pub const TIME: u32 = 1;
pub const DAILY: u32 = 2;
pub const WEEKLY: u32 = 3;
pub const IDLE: u32 = 6;
pub const REGISTRATION_TRIGGER: u32 = 7;
pub const BOOT: u32 = 8;
pub const LOGON: u32 = 9;

const DELAY: &[Prop] = &[p("Delay", Ty::Text, "", "Delay")];
const RANDOM_DELAY: &[Prop] = &[p("RandomDelay", Ty::Text, "", "RandomDelay")];
const DAILY_PROPS: &[Prop] = &[p("RandomDelay", Ty::Text, "", "RandomDelay"), p("DaysInterval", Ty::Short, "1", "ScheduleByDay/DaysInterval")];
const WEEKLY_PROPS: &[Prop] = &[
    p("RandomDelay", Ty::Text, "", "RandomDelay"),
    // A bit for each day, Sunday 1 to Saturday 0x40.
    p("DaysOfWeek", Ty::Short, "0", "ScheduleByWeek/DaysOfWeek"),
    p("WeeksInterval", Ty::Short, "1", "ScheduleByWeek/WeeksInterval"),
];
const LOGON_PROPS: &[Prop] = &[p("UserId", Ty::Text, "", "UserId"), p("Delay", Ty::Text, "", "Delay")];

/// A trigger type's own properties (after ITrigger's) and its element.
pub fn trigger_kind(kind: u32) -> Option<(&'static str, &'static [Prop])> {
    Some(match kind {
        TIME => ("TimeTrigger", RANDOM_DELAY),
        DAILY => ("CalendarTrigger", DAILY_PROPS),
        WEEKLY => ("CalendarTrigger", WEEKLY_PROPS),
        IDLE => ("IdleTrigger", &[]),
        REGISTRATION_TRIGGER => ("RegistrationTrigger", DELAY),
        BOOT => ("BootTrigger", DELAY),
        LOGON => ("LogonTrigger", LOGON_PROPS),
        _ => return None,
    })
}

/// Every property of a trigger of `kind`.
pub fn trigger_props(kind: u32) -> Vec<Prop> {
    let own = trigger_kind(kind).map(|(_, own)| own).unwrap_or(&[]);
    TRIGGER_BASE.iter().chain(own).copied().collect()
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Properties set, by name, in XML text form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Props(pub Vec<(String, String)>);

impl Props {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, name: &str, value: Option<String>) {
        self.0.retain(|(n, _)| n != name);
        if let Some(value) = value {
            self.0.push((name.into(), value));
        }
    }

    /// The value or the property's default (None: neither).
    pub fn value(&self, prop: &Prop) -> Option<String> {
        self.get(prop.name).map(str::to_owned).or_else(|| (!prop.default.is_empty()).then(|| prop.default.to_owned()))
    }

    pub fn flag(&self, prop: &Prop) -> bool {
        self.value(prop).is_some_and(|v| v == "true" || v == "1")
    }
}

/// A property's spec by name.
pub fn find(props: &[Prop], name: &str) -> Option<Prop> {
    props.iter().find(|p| p.name == name).copied()
}

/// A property's number (enums by their name's place).
pub fn number(prop: &Prop, text: &str) -> i64 {
    match prop.ty {
        Ty::Bool => i64::from(text == "true" || text == "1"),
        Ty::Enum(names) => names.iter().position(|n| !n.is_empty() && n.eq_ignore_ascii_case(text)).map_or_else(|| text.parse().unwrap_or(0), |i| i as i64),
        _ => text.trim().parse().unwrap_or(0),
    }
}

/// A number as a property's text.
pub fn text_of(prop: &Prop, value: i64) -> String {
    match prop.ty {
        Ty::Bool => String::from(if value != 0 { "true" } else { "false" }),
        Ty::Enum(names) => names.get(value as usize).filter(|n| !n.is_empty()).map_or_else(|| value.to_string(), |n| (*n).to_owned()),
        _ => value.to_string(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trigger {
    /// TASK_TRIGGER_TYPE2.
    pub kind: u32,
    pub props: Props,
}

impl Trigger {
    pub fn value(&self, name: &str) -> Option<String> {
        find(&trigger_props(self.kind), name).and_then(|p| self.props.value(&p))
    }

    pub fn enabled(&self) -> bool {
        self.value("Enabled").is_none_or(|v| v == "true")
    }
}

/// An action: always an Exec (TASK_ACTION_EXEC), the one kind served.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub props: Props,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskDef {
    pub registration: Props,
    pub triggers: Vec<Trigger>,
    pub settings: Props,
    pub principal: Props,
    pub actions: Vec<Action>,
    pub actions_context: Option<String>,
    pub data: Option<String>,
}

impl TaskDef {
    pub fn setting(&self, name: &str) -> Option<String> {
        find(SETTINGS, name).and_then(|p| self.settings.value(&p))
    }

    pub fn enabled(&self) -> bool {
        self.setting("Enabled").is_none_or(|v| v == "true")
    }
}

// ── Writing ──────────────────────────────────────────────────────────────

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Elements (`a/b` paths) and their text, nested, in the order given:
/// paths sharing a first element go in one element.
fn elements(out: &mut String, indent: usize, entries: &[(Vec<String>, String)]) {
    let mut done: Vec<&str> = Vec::new();
    for (path, _) in entries {
        let first = path[0].as_str();
        if done.contains(&first) {
            continue;
        }
        done.push(first);
        let pad = "  ".repeat(indent);
        let inner: Vec<(Vec<String>, String)> =
            entries.iter().filter(|(p, _)| p[0] == first && p.len() > 1).map(|(p, v)| (p[1..].to_vec(), v.clone())).collect();
        if inner.is_empty() {
            let text = entries.iter().find(|(p, _)| p[0] == first).map(|(_, v)| v.as_str()).unwrap_or("");
            if text.is_empty() {
                out.push_str(&format!("{pad}<{first} />\r\n"));
            } else {
                out.push_str(&format!("{pad}<{first}>{}</{first}>\r\n", escape(text)));
            }
        } else {
            out.push_str(&format!("{pad}<{first}>\r\n"));
            elements(out, indent + 1, &inner);
            out.push_str(&format!("{pad}</{first}>\r\n"));
        }
    }
}

/// A part's set properties as (path, text), in spec order, and its
/// attributes.
fn part(props: &Props, specs: &[Prop]) -> (Vec<(Vec<String>, String)>, Vec<(String, String)>) {
    let mut entries = Vec::new();
    let mut attributes = Vec::new();
    for spec in specs {
        let Some(value) = props.get(spec.name) else { continue };
        if spec.xml.is_empty() {
            continue;
        }
        if let Some(attribute) = spec.xml.strip_prefix('@') {
            attributes.push((attribute.to_owned(), value.to_owned()));
        } else if spec.name == "DaysOfWeek" {
            let bits: i64 = value.parse().unwrap_or(0);
            for (i, day) in DAYS.iter().enumerate() {
                if bits & (1 << i) != 0 {
                    entries.push((vec!["ScheduleByWeek".into(), "DaysOfWeek".into(), (*day).into()], String::new()));
                }
            }
        } else {
            entries.push((spec.xml.split('/').map(String::from).collect(), value.to_owned()));
        }
    }
    (entries, attributes)
}

fn open(out: &mut String, indent: usize, name: &str, attributes: &[(String, String)], empty: bool) {
    out.push_str(&"  ".repeat(indent));
    out.push('<');
    out.push_str(name);
    for (attribute, value) in attributes {
        out.push_str(&format!(" {attribute}=\"{}\"", escape(value)));
    }
    out.push_str(if empty { " />\r\n" } else { ">\r\n" });
}

fn section(out: &mut String, indent: usize, name: &str, props: &Props, specs: &[Prop]) {
    let (entries, attributes) = part(props, specs);
    open(out, indent, name, &attributes, entries.is_empty());
    if !entries.is_empty() {
        elements(out, indent + 1, &entries);
        out.push_str(&format!("{}</{name}>\r\n", "  ".repeat(indent)));
    }
}

/// The task's XML (as text; the store writes it in UTF-16).
pub fn to_xml(task: &TaskDef) -> String {
    let compatibility = find(SETTINGS, "Compatibility").and_then(|p| task.settings.value(&p)).and_then(|v| v.parse::<usize>().ok()).unwrap_or(2);
    let version = ["1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6"].get(compatibility).copied().unwrap_or("1.2");
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n");
    out.push_str(&format!("<Task version=\"{version}\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n"));
    section(&mut out, 1, "RegistrationInfo", &task.registration, REGISTRATION);
    if task.triggers.is_empty() {
        out.push_str("  <Triggers />\r\n");
    } else {
        out.push_str("  <Triggers>\r\n");
        for trigger in &task.triggers {
            let Some((element, _)) = trigger_kind(trigger.kind) else { continue };
            section(&mut out, 2, element, &trigger.props, &trigger_props(trigger.kind));
        }
        out.push_str("  </Triggers>\r\n");
    }
    out.push_str("  <Principals>\r\n");
    let mut principal = task.principal.clone();
    if principal.get("Id").is_none() {
        principal.set("Id", Some("Author".into()));
    }
    section(&mut out, 2, "Principal", &principal, PRINCIPAL);
    out.push_str("  </Principals>\r\n");
    section(&mut out, 1, "Settings", &task.settings, SETTINGS);
    if let Some(data) = &task.data {
        out.push_str(&format!("  <Data>{}</Data>\r\n", escape(data)));
    }
    let context = task.actions_context.clone().unwrap_or_else(|| principal.get("Id").unwrap_or("Author").to_owned());
    out.push_str(&format!("  <Actions Context=\"{}\">\r\n", escape(&context)));
    for action in &task.actions {
        section(&mut out, 2, "Exec", &action.props, ACTION);
    }
    out.push_str("  </Actions>\r\n</Task>\r\n");
    out
}

// ── Reading ──────────────────────────────────────────────────────────────

fn children(doc: &Document, node: usize) -> impl Iterator<Item = usize> + '_ {
    doc.nodes[node].children.iter().copied().filter(move |&c| doc.nodes[c].kind == NodeKind::Element)
}

fn child(doc: &Document, node: usize, name: &str) -> Option<usize> {
    children(doc, node).find(|&c| xml::local(&doc.nodes[c].name).eq_ignore_ascii_case(name))
}

fn read_part(doc: &Document, node: usize, specs: &[Prop]) -> Props {
    let mut props = Props::default();
    for spec in specs {
        if spec.xml.is_empty() {
            continue;
        }
        if let Some(attribute) = spec.xml.strip_prefix('@') {
            if let Some(value) = doc.attribute(node, attribute) {
                props.set(spec.name, Some(value.to_owned()));
            }
            continue;
        }
        let mut at = Some(node);
        for step in spec.xml.split('/') {
            at = at.and_then(|n| child(doc, n, step));
        }
        let Some(found) = at else { continue };
        let value = if spec.name == "DaysOfWeek" {
            let bits = children(doc, found)
                .filter_map(|c| DAYS.iter().position(|d| d.eq_ignore_ascii_case(xml::local(&doc.nodes[c].name))))
                .fold(0i64, |bits, i| bits | (1 << i));
            bits.to_string()
        } else {
            doc.text(found).trim().to_owned()
        };
        props.set(spec.name, Some(value));
    }
    props
}

/// A task from its XML (None: not a task).
pub fn from_xml(bytes: &[u8]) -> Option<TaskDef> {
    let doc = Document::parse(bytes).ok()?;
    let task = children(&doc, 0).find(|&c| xml::local(&doc.nodes[c].name) == "Task")?;
    let mut def = TaskDef::default();
    if let Some(node) = child(&doc, task, "RegistrationInfo") {
        def.registration = read_part(&doc, node, REGISTRATION);
    }
    if let Some(node) = child(&doc, task, "Triggers") {
        for trigger in children(&doc, node) {
            let name = xml::local(&doc.nodes[trigger].name);
            let kind = match name {
                "TimeTrigger" => TIME,
                "CalendarTrigger" if child(&doc, trigger, "ScheduleByWeek").is_some() => WEEKLY,
                "CalendarTrigger" => DAILY,
                "IdleTrigger" => IDLE,
                "RegistrationTrigger" => REGISTRATION_TRIGGER,
                "BootTrigger" => BOOT,
                "LogonTrigger" => LOGON,
                _ => continue,
            };
            def.triggers.push(Trigger { kind, props: read_part(&doc, trigger, &trigger_props(kind)) });
        }
    }
    if let Some(node) = child(&doc, task, "Principals").and_then(|n| child(&doc, n, "Principal")) {
        def.principal = read_part(&doc, node, PRINCIPAL);
    }
    if let Some(node) = child(&doc, task, "Settings") {
        def.settings = read_part(&doc, node, SETTINGS);
    }
    let version = doc.attribute(task, "version").unwrap_or("1.2");
    let compatibility = ["1.0", "1.1", "1.2", "1.3", "1.4", "1.5", "1.6"].iter().position(|v| *v == version).unwrap_or(2);
    if compatibility != 2 {
        def.settings.set("Compatibility", Some(compatibility.to_string()));
    }
    def.data = child(&doc, task, "Data").map(|n| doc.text(n));
    if let Some(node) = child(&doc, task, "Actions") {
        def.actions_context = doc.attribute(node, "Context").map(str::to_owned);
        for action in children(&doc, node).filter(|&c| xml::local(&doc.nodes[c].name) == "Exec") {
            def.actions.push(Action { props: read_part(&doc, action, ACTION) });
        }
    }
    Some(def)
}

/// The XML in UTF-16 with its byte order mark, as Windows writes task files.
pub fn utf16_file(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

#[cfg(test)]
pub mod tests_support {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// The task Firefox's default browser agent registers.
    pub fn task() -> TaskDef {
        let mut def = TaskDef::default();
        def.registration.set("Description", Some("The Default Browser Agent task checks when the default changes".into()));
        def.registration.set("Author", Some("Mozilla".into()));
        for (name, value) in [("DisallowStartIfOnBatteries", "false"), ("MultipleInstances", "IgnoreNew"), ("StartWhenAvailable", "true"), ("StopIfGoingOnBatteries", "false"), ("ExecutionTimeLimit", "PT12H5M")] {
            def.settings.set(name, Some(value.into()));
        }
        let mut trigger = Trigger { kind: DAILY, props: Props::default() };
        trigger.props.set("StartBoundary", Some("2026-12-05T09:59:00Z".into()));
        trigger.props.set("DaysInterval", Some("1".into()));
        def.triggers.push(trigger);
        let mut action = Action::default();
        action.props.set("Path", Some("C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe".into()));
        action.props.set("Arguments", Some("do-task \"308046B0AF4A39CB\"".into()));
        def.actions.push(action);
        def.principal.set("UserId", Some("S-1-5-21-1-2-3-1001".into()));
        def.principal.set("LogonType", Some("InteractiveToken".into()));
        def
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn a_task_round_trips_through_its_xml() {
        let def = tests_support::task();
        let text = to_xml(&def);
        assert!(text.contains("<CalendarTrigger>"), "{text}");
        assert!(text.contains("<ScheduleByDay>\r\n        <DaysInterval>1</DaysInterval>"), "{text}");
        assert!(text.contains("<Command>C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe</Command>"));
        assert!(text.contains("<Arguments>do-task &quot;308046B0AF4A39CB&quot;</Arguments>"));
        assert!(text.contains("<Actions Context=\"Author\">"));
        assert!(text.contains("<Principal id=\"Author\">"));
        let back = from_xml(&utf16_file(&text)).unwrap();
        assert_eq!(back.triggers, def.triggers);
        assert_eq!(back.actions, def.actions);
        let sorted = |props: &Props| {
            let mut all = props.0.clone();
            all.sort();
            all
        };
        assert_eq!(sorted(&back.registration), sorted(&def.registration));
        assert_eq!(sorted(&back.settings), sorted(&def.settings));
        assert_eq!(back.principal.get("UserId"), Some("S-1-5-21-1-2-3-1001"));
        assert_eq!(back.principal.get("LogonType"), Some("InteractiveToken"));
    }

    #[test]
    fn unset_properties_read_as_windows_defaults() {
        let def = TaskDef::default();
        assert_eq!(def.setting("ExecutionTimeLimit").as_deref(), Some("PT72H"));
        assert_eq!(def.setting("DisallowStartIfOnBatteries").as_deref(), Some("true"));
        assert!(def.enabled());
        let trigger = Trigger { kind: DAILY, props: Props::default() };
        assert_eq!(trigger.value("DaysInterval").as_deref(), Some("1"));
        assert!(trigger.enabled());
        let multiple = find(SETTINGS, "MultipleInstances").unwrap();
        assert_eq!(number(&multiple, "IgnoreNew"), 2);
        assert_eq!(text_of(&multiple, 0), "Parallel");
        let logon = find(PRINCIPAL, "LogonType").unwrap();
        assert_eq!(text_of(&logon, 3), "InteractiveToken");
    }

    #[test]
    fn weekly_and_logon_triggers_are_read_as_windows_writes_them() {
        let text = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.4\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
            <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>PC\\Bob</UserId><Delay>PT30S</Delay></LogonTrigger>\
            <CalendarTrigger><StartBoundary>2026-01-01T08:00:00</StartBoundary><ScheduleByWeek><DaysOfWeek><Monday /><Friday /></DaysOfWeek><WeeksInterval>2</WeeksInterval></ScheduleByWeek></CalendarTrigger>\
            <EventTrigger><Subscription>x</Subscription></EventTrigger></Triggers>\
            <Actions Context=\"Author\"><Exec><Command>notepad.exe</Command></Exec></Actions></Task>";
        let def = from_xml(text.as_bytes()).unwrap();
        assert_eq!(def.triggers.len(), 2, "the event trigger is not one served");
        assert_eq!(def.triggers[0].kind, LOGON);
        assert_eq!(def.triggers[0].value("Delay").as_deref(), Some("PT30S"));
        assert_eq!(def.triggers[1].kind, WEEKLY);
        assert_eq!(def.triggers[1].value("DaysOfWeek").as_deref(), Some("34"));
        assert_eq!(def.settings.get("Compatibility"), Some("4"));
        let again = to_xml(&def);
        assert!(again.contains("<Monday />") && again.contains("<Friday />"), "{again}");
        assert!(again.starts_with("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.4\""));
        assert_eq!(from_xml(again.as_bytes()).unwrap().triggers, def.triggers);
        assert!(from_xml(b"<NotATask/>").is_none());
    }
}
