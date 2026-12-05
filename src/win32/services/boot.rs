//! The services that start when OTW starts: what Windows' `services.exe`
//! does at boot. Every service set to start automatically
//! (`SERVICE_AUTO_START`) is started as `StartService` starts it, as
//! LocalSystem and outside any user's session, before anyone logs on:
//! each after what it depends on (`DependOnService`, and the services of
//! the load-order groups in `DependOnGroup`), the delayed ones
//! (`DelayedAutostart`) a while after the rest. What cannot start is
//! logged, and the rest go on.
//!
//! [`plan`] puts the services in order (nothing runs); [`run`] starts
//! them, in the built-in `services.exe` the desktop starts at boot.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, HashSet};

use super::*;
use crate::win32::{ApiContext, GuestMemory};

/// The program the desktop runs at boot, as LocalSystem.
pub const PROGRAM: &str = "C:\\WINDOWS\\SYSTEM\\services.exe";
pub const COMMAND_LINE: &str = "services.exe";

/// Windows' own services that OTW provides itself, built in (RPC, the
/// network, the event log...): a service that depends on one of them
/// finds it running, though the registry has no key for it.
pub const BUILT_IN: &[&str] = &[
    "RpcSs", "RpcEptMapper", "DcomLaunch", "Tcpip", "Tcpip6", "Afd", "NSI", "Dhcp", "Dnscache", "LanmanWorkstation", "LanmanServer", "EventLog", "PlugPlay", "Power",
    "Winmgmt", "CryptSvc", "BFE", "MpsSvc", "SamSs", "Schedule", "ProfSvc", "HTTP", "Netman", "nsiproxy", "Mup", "Netlogon", "Browser", "Audiosrv", "AudioEndpointBuilder",
];

/// One service in the order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Planned {
    /// Start it once the services `needs` names run.
    Start { name: String, needs: Vec<String> },
    /// It cannot start (a dependency that does not exist: 1075; a circle
    /// of dependencies: 1059; one that cannot start: 1068).
    Fail { name: String, error: u32 },
}

impl Planned {
    pub fn name(&self) -> &str {
        match self {
            Planned::Start { name, .. } | Planned::Fail { name, .. } => name,
        }
    }
}

/// The order services start in at boot: the automatic ones and what they
/// depend on, then the delayed automatic ones (and what they depend on
/// that has not started).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub first: Vec<Planned>,
    pub delayed: Vec<Planned>,
}

fn runs_in_a_process(config: &Config) -> bool {
    config.service_type & (SERVICE_WIN32_OWN_PROCESS | SERVICE_WIN32_SHARE_PROCESS) != 0
}

fn automatic(config: &Config) -> bool {
    config.start == SERVICE_AUTO_START && runs_in_a_process(config)
}

/// Visiting a service: in progress (a circle when met again), or planned
/// (whether it can start).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Visiting,
    Planned(bool),
}

struct Planner<'a> {
    services: &'a [Config],
    by_name: HashMap<String, usize>,
    marks: HashMap<String, Mark>,
}

impl Planner<'_> {
    /// What `config` needs started first: the services it names, and the
    /// automatic services of the groups it names. Err for a service that
    /// is not there.
    fn needs(&self, config: &Config) -> Result<Vec<String>, u32> {
        let mut needs = Vec::new();
        for dependency in &config.dependencies {
            if let Some(group) = dependency.strip_prefix('+') {
                // The group's members that start automatically (an empty
                // group holds nothing up).
                let mut members: Vec<&Config> = self.services.iter().filter(|s| s.group.eq_ignore_ascii_case(group) && automatic(s)).collect();
                members.sort_by_key(|s| s.name.to_ascii_lowercase());
                needs.extend(members.into_iter().map(|s| s.name.clone()));
            } else if let Some(&at) = self.by_name.get(&id(dependency)) {
                let found = &self.services[at];
                if runs_in_a_process(found) {
                    needs.push(found.name.clone());
                }
                // (A driver: OTW has none to load; nothing to wait for.)
            } else if !BUILT_IN.iter().any(|b| b.eq_ignore_ascii_case(dependency)) {
                return Err(ERROR_SERVICE_DEPENDENCY_DELETED);
            }
        }
        needs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Ok(needs)
    }

    /// Plan `name` after what it needs; whether it can start.
    fn visit(&mut self, name: &str, out: &mut Vec<Planned>) -> bool {
        let key = id(name);
        match self.marks.get(&key) {
            Some(Mark::Planned(ok)) => return *ok,
            Some(Mark::Visiting) => return false,
            None => {}
        }
        self.marks.insert(key.clone(), Mark::Visiting);
        let services = self.services;
        let config = &services[self.by_name[&key]];
        let result = match self.needs(config) {
            Err(error) => Err(error),
            Ok(needs) => {
                let mut error = None;
                for need in &needs {
                    if self.marks.get(&id(need)) == Some(&Mark::Visiting) {
                        error = Some(ERROR_CIRCULAR_DEPENDENCY);
                    } else if !self.visit(need, out) && error.is_none() {
                        error = Some(ERROR_SERVICE_DEPENDENCY_FAIL);
                    }
                }
                error.map_or(Ok(needs), Err)
            }
        };
        let name = config.name.clone();
        let ok = result.is_ok();
        out.push(match result {
            Ok(needs) => Planned::Start { name, needs },
            Err(error) => Planned::Fail { name, error },
        });
        self.marks.insert(key, Mark::Planned(ok));
        ok
    }
}

/// The order to start `services` in at boot (all the services there are:
/// the dependencies are looked up among them). Within each phase the
/// automatic services go by load-order group (`group_order`: the
/// ServiceGroupOrder list; groups not in it after) and then by name; each
/// comes after what it depends on.
pub fn plan(services: &[Config], group_order: &[String]) -> Plan {
    let mut planner = Planner { services, by_name: services.iter().enumerate().map(|(i, s)| (id(&s.name), i)).collect(), marks: HashMap::new() };
    let rank = |config: &Config| {
        let group = group_order.iter().position(|g| !config.group.is_empty() && g.eq_ignore_ascii_case(&config.group)).unwrap_or(group_order.len());
        (group, config.name.to_ascii_lowercase())
    };
    let mut roots: Vec<&Config> = services.iter().filter(|s| automatic(s)).collect();
    roots.sort_by_key(|s| rank(s));
    let mut result = Plan::default();
    for config in roots.iter().filter(|s| !s.delayed) {
        planner.visit(&config.name, &mut result.first);
    }
    for config in roots.iter().filter(|s| s.delayed) {
        planner.visit(&config.name, &mut result.delayed);
    }
    result
}

/// The services as the registry has them, but those marked for deletion.
pub fn services() -> Vec<Config> {
    names().into_iter().filter(|n| !marked_for_delete(n)).filter_map(|n| config(&n)).collect()
}

/// Windows' load-order groups, in order
/// (`HKLM\SYSTEM\CurrentControlSet\Control\ServiceGroupOrder`, `List`).
pub fn group_order() -> Vec<String> {
    crate::win32::registry::query("HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\ServiceGroupOrder", "List")
        .map(|(_, data)| data.split(|&b| b == 0).filter(|s| !s.is_empty()).map(crate::win32::unicode::ansi_to_string).collect())
        .unwrap_or_default()
}

/// How long after the other automatic services the delayed ones start:
/// two minutes, as on Windows.
pub fn delayed_wait_ms() -> u64 {
    120_000
}

/// How the boot went for each service: whether it is running.
pub type Outcome = Vec<(String, Result<(), u32>)>;

fn log_failure(name: &str, error: u32) {
    let text = crate::win32::misc::system_message(error).unwrap_or("");
    eprintln!("[services] boot: {name} did not start: error {error}: {text}");
}

/// Start the automatic services (`plan`), as the calling process
/// (services.exe, LocalSystem), the delayed ones `delayed_ms` after the
/// others. Failures are logged; the rest go on.
pub fn run<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, delayed_ms: u64) -> Outcome {
    let plan = plan(&services(), &group_order());
    eprintln!(
        "[services] boot: {} automatic services to start, {} delayed",
        plan.first.iter().filter(|p| matches!(p, Planned::Start { .. })).count(),
        plan.delayed.iter().filter(|p| matches!(p, Planned::Start { .. })).count()
    );
    // The services something waits for: those must be RUNNING, not only
    // connected, before what depends on them starts.
    let needed: HashSet<String> = plan.first.iter().chain(&plan.delayed).flat_map(|p| match p {
        Planned::Start { needs, .. } => needs.iter().map(|n| id(n)).collect(),
        Planned::Fail { .. } => Vec::new(),
    }).collect();
    let mut outcome: Outcome = Vec::new();
    let mut running: HashMap<String, bool> = HashMap::new();
    for (phase, steps) in [(false, &plan.first), (true, &plan.delayed)] {
        if phase && !steps.is_empty() && delayed_ms > 0 {
            eprintln!("[services] boot: the delayed services start in {} s", delayed_ms / 1000);
            let began = std::time::Instant::now();
            while (began.elapsed().as_millis() as u64) < delayed_ms {
                crate::win32::sync::pause(ctx, memory, 50);
            }
        }
        for step in steps {
            let result = match step {
                Planned::Fail { error, .. } => Err(*error),
                Planned::Start { name, needs } => {
                    if needs.iter().any(|n| running.get(&id(n)) != Some(&true)) {
                        Err(ERROR_SERVICE_DEPENDENCY_FAIL)
                    } else {
                        start_one(ctx, memory, name, needed.contains(&id(name)))
                    }
                }
            };
            match result {
                Ok(()) => eprintln!("[services] boot: {} started (process {:#x})", step.name(), status(step.name()).pid),
                Err(error) => log_failure(step.name(), error),
            }
            running.insert(id(step.name()), result.is_ok());
            outcome.push((step.name().to_string(), result));
        }
    }
    outcome
}

/// Start one service as StartService does; when others depend on it,
/// wait (as long as StartService would) for it to say it is RUNNING.
fn start_one<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, wait_running: bool) -> Result<(), u32> {
    let current = status(name);
    if current.state == SERVICE_RUNNING {
        return Ok(());
    }
    loop {
        match api::start_service(ctx, memory, name, &[]) {
            Ok(true) => break,
            Ok(false) => continue,
            Err(ERROR_SERVICE_ALREADY_RUNNING) => break,
            Err(error) => return Err(error),
        }
    }
    if !wait_running {
        return Ok(());
    }
    let began = std::time::Instant::now();
    loop {
        match status(name).state {
            SERVICE_RUNNING => return Ok(()),
            // It stopped on its own: why it said, or that its process ended.
            SERVICE_STOPPED | SERVICE_STOP_PENDING => {
                let code = status(name).win32_exit_code;
                return Err(if code == 0 { ERROR_PROCESS_ABORTED } else { code });
            }
            _ => {}
        }
        if began.elapsed().as_millis() as u64 >= WAIT_MS {
            return Err(ERROR_SERVICE_REQUEST_TIMEOUT);
        }
        crate::win32::sync::pause(ctx, memory, 20);
    }
}
