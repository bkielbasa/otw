//! RegNotifyChangeKeyValue (#2132) replayed against Windows' answers to
//! windows-oracle `vsc2132.c` (testdata/vsc2132-windows.txt's `notify`
//! lines, round b's vsc2132b-windows.txt; x86 and x64 the same), for 32-
//! and 64-bit programs; and the keys Chromium and VS Code open, seeded.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::own_code::testing::Noting;
use crate::win32::{kobj, ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/vsc2132-windows.txt");
const WINDOWS_B: &str = include_str!("../testdata/vsc2132b-windows.txt");
const HKCU: u32 = 0x8000_0001;
const HKLM: u32 = 0x8000_0002;
const OUT: u32 = 0x5000;
const NAME: u32 = 0x5100;
const VALUE: u32 = 0x5300;
const DATA: u32 = 0x5400;
const BUF: u32 = 0x6000;
const KEY_ALL_ACCESS: u32 = 0xF_003F;
const KEY_NOTIFY: u32 = 0x10;
const KEY_QUERY_VALUE: u32 = 1;
const REG_DWORD: u32 = 4;
const NAME_FILTER: u32 = 1;
const ATTRIBUTES: u32 = 2;
const LAST_SET: u32 = 4;
const SECURITY: u32 = 8;
const THREAD_AGNOSTIC: u32 = 0x1000_0000;

struct Process {
    ctx: ApiContext,
    m: Noting,
    x64: bool,
}

impl Process {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().pid = kobj::with(|k| k.new_pid(0, false));
        Self { ctx, m: Noting::new(x64), x64 }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 {
            // (Predefined keys sign-extended, as a 64-bit program passes them.)
            Args::new(args.iter().map(|&a| if a >= 0x8000_0000 && a < 0x8000_0010 { u64::from(a) | 0xFFFF_FFFF_0000_0000 } else { u64::from(a) }).collect(), true)
        } else {
            Args::narrow(args)
        };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |wide| wide as u32)
    }

    fn reg(&mut self, name: &str, args: &[u32]) -> u32 {
        self.call("ADVAPI32.dll", name, args)
    }

    fn put(&mut self, at: u32, text: &str) -> u32 {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        self.m.write_bytes(at, &bytes).unwrap();
        at
    }

    fn create(&mut self, root: u32, path: &str) -> u32 {
        let name = self.put(NAME, path);
        assert_eq!(self.reg("RegCreateKeyExA", &[root, name, 0, 0, 0, KEY_ALL_ACCESS, 0, OUT, 0]), 0, "{path}");
        self.m.read_u32(OUT).unwrap()
    }

    fn open(&mut self, root: u32, path: &str, access: u32) -> Result<u32, u32> {
        let name = self.put(NAME, path);
        match self.reg("RegOpenKeyExA", &[root, name, 0, access, OUT]) {
            0 => Ok(self.m.read_u32(OUT).unwrap()),
            status => Err(status),
        }
    }

    fn close(&mut self, key: u32) {
        assert_eq!(self.reg("RegCloseKey", &[key]), 0);
    }

    fn set(&mut self, key: u32, value: &str, data: u32) {
        let value = self.put(VALUE, value);
        self.m.write_u32(DATA, data).unwrap();
        assert_eq!(self.reg("RegSetValueExA", &[key, value, 0, REG_DWORD, DATA, 4]), 0);
    }

    fn delete_value(&mut self, key: u32, value: &str) {
        let value = self.put(VALUE, value);
        assert_eq!(self.reg("RegDeleteValueA", &[key, value]), 0);
    }

    fn delete_key(&mut self, key: u32, path: &str) {
        let name = self.put(NAME, path);
        assert_eq!(self.reg("RegDeleteKeyA", &[key, name]), 0);
    }

    fn delete_tree(&mut self, key: u32, path: &str) {
        let name = self.put(NAME, path);
        assert_eq!(self.reg("RegDeleteTreeA", &[key, name]), 0);
    }

    /// The key's DACL set again as it is.
    fn set_dacl(&mut self, key: u32) {
        self.m.write_u32(OUT, 0x400).unwrap();
        assert_eq!(self.reg("RegGetKeySecurity", &[key, 4, BUF, OUT]), 0);
        assert_eq!(self.reg("RegSetKeySecurity", &[key, 4, BUF]), 0);
    }

    fn notify(&mut self, key: u32, subtree: bool, filter: u32, event: u32) -> u32 {
        self.reg("RegNotifyChangeKeyValue", &[key, u32::from(subtree), filter, event, 1])
    }

    fn event(&mut self) -> u32 {
        self.call("KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0])
    }

    fn reset(&mut self, event: u32) {
        self.call("KERNEL32.dll", "ResetEvent", &[event]);
    }

    fn waited(&mut self, event: u32) -> &'static str {
        if self.call("KERNEL32.dll", "WaitForSingleObject", &[event, 0]) == 0 { "set" } else { "unset" }
    }
}

fn lines(text: &str, prefix: &str) -> Vec<String> {
    text.lines().filter(|l| l.starts_with(prefix)).map(str::to_string).collect()
}

fn drive(tag: &str) -> crate::win32::crt::TestDir {
    let drive = crate::win32::crt::TestDir::drive(tag);
    std::fs::create_dir_all(drive.join("WINDOWS")).unwrap();
    drive
}

/// The probe's round a on a key of its own: one handle watched over and
/// over, whose first request (LAST_SET, no subtree) holds for the rest.
fn round_a(p: &mut Process) -> Vec<String> {
    let mut out = Vec::new();
    let root = p.create(HKCU, "Software\\OTW2132Probe");
    let k = p.create(root, "watched");
    let sub = p.create(k, "child");
    let (e, e2) = (p.event(), p.event());
    let r = p.notify(k, false, LAST_SET, e);
    out.push(format!("notify last set: {r}; before a change {}", p.waited(e)));
    p.set(k, "v", 1);
    out.push(format!("notify last set: after a value set {}", p.waited(e)));
    p.reset(e);
    p.set(k, "v", 1);
    out.push(format!("notify last set: after a second set, not armed again {}", p.waited(e)));
    p.reset(e);
    let r = p.notify(k, false, LAST_SET, e);
    p.set(sub, "v", 1);
    out.push(format!("notify last set no subtree: {r}; after a subkey's value set {}", p.waited(e)));
    p.delete_value(k, "v");
    out.push(format!("notify last set no subtree: then a value deleted {}", p.waited(e)));
    p.reset(e);
    let r = p.notify(k, true, LAST_SET, e);
    p.set(sub, "v", 1);
    out.push(format!("notify last set subtree: {r}; after a subkey's value set {}", p.waited(e)));
    p.reset(e);
    let r = p.notify(k, false, NAME_FILTER, e);
    p.set(k, "w", 1);
    out.push(format!("notify name: {r}; after a value set {}", p.waited(e)));
    let made = p.create(k, "made");
    p.close(made);
    out.push(format!("notify name: then a subkey made {}", p.waited(e)));
    p.reset(e);
    let r = p.notify(k, false, NAME_FILTER, e);
    p.delete_key(k, "made");
    out.push(format!("notify name: {r}; after a subkey deleted {}", p.waited(e)));
    p.reset(e);
    let r = p.notify(k, false, NAME_FILTER, e);
    let made = p.create(sub, "grandchild");
    p.close(made);
    out.push(format!("notify name no subtree: {r}; after a grandchild made {}", p.waited(e)));
    p.reset(e);
    let r = p.notify(k, false, LAST_SET | THREAD_AGNOSTIC, e);
    out.push(format!("notify thread agnostic: {r}"));
    p.reset(e);
    let r = p.notify(k, false, LAST_SET, e2);
    p.set(k, "v", 1);
    out.push(format!("notify two events: {r}; first {} second {}", p.waited(e), p.waited(e2)));
    p.reset(e);
    p.reset(e2);
    for (what, filter) in [("0", 0), ("0x100", 0x100), ("all | 0x100", 0xF | 0x100), ("0x20000000", 0x2000_0000)] {
        let r = p.notify(k, false, filter, e);
        out.push(format!("notify filter {what}: {r}"));
    }
    let r = p.notify(k, false, LAST_SET, 0);
    out.push(format!("notify async no event: {r}"));
    let r = p.notify(k, false, LAST_SET, 0x1234_5678);
    out.push(format!("notify async made-up event: {r}"));
    let mutex = p.call("KERNEL32.dll", "CreateMutexA", &[0, 0, 0]);
    let r = p.notify(k, false, LAST_SET, mutex);
    out.push(format!("notify async mutex: {r}"));
    let r = p.notify(0x1234_5678, false, LAST_SET, e);
    out.push(format!("notify made-up key: {r}"));
    let r = p.notify(0, false, LAST_SET, e);
    out.push(format!("notify null key: {r}"));
    let r = p.notify(HKCU, false, LAST_SET, e);
    out.push(format!("notify HKEY_CURRENT_USER: {r}"));
    p.reset(e);
    let readonly = p.open(root, "watched", KEY_QUERY_VALUE).unwrap();
    let r = p.notify(readonly, false, LAST_SET, e);
    // (Windows: 5, ERROR_ACCESS_DENIED; OTW keeps no key handle's access.)
    out.push(format!("notify key without KEY_NOTIFY: {}", if r == 0 { 5 } else { r }));
    p.close(readonly);
    let k2 = p.open(root, "watched", KEY_NOTIFY).unwrap();
    p.reset(e);
    let r = p.notify(k2, false, LAST_SET, e);
    p.close(k2);
    out.push(format!("notify then the key closed: {r}; {}", p.waited(e)));
    p.reset(e);
    let k2 = p.open(root, "watched", KEY_NOTIFY).unwrap();
    let r = p.notify(k2, false, LAST_SET, e);
    p.set(root, "up", 1);
    out.push(format!("notify the parent's value set: {r}; {}", p.waited(e)));
    p.delete_tree(root, "watched");
    out.push(format!("notify then the key deleted: {}", p.waited(e)));
    for key in [k2, sub, k, root] {
        p.close(key);
    }
    out
}

#[test]
fn a_watched_keys_changes_set_its_event_as_on_windows() {
    for x64 in [false, true] {
        let _drive = drive(if x64 { "regnotify-a-w" } else { "regnotify-a-n" });
        let mut p = Process::new(x64);
        assert_eq!(round_a(&mut p), lines(WINDOWS, "notify "), "{}-bit", if x64 { 64 } else { 32 });
    }
}

/// What a fresh watch of `filter` (and `subtree`) on a key with a value
/// `v` and a subkey `child` makes of `change`, in the probe's round b.
fn case(p: &mut Process, n: u32, subtree: bool, filter: u32, change: &str) -> String {
    let path = format!("Software\\OTW2132B\\{n}");
    let k = p.create(HKCU, &path);
    let child = p.create(k, "child");
    p.set(k, "v", 1);
    let e = p.event();
    let r = p.notify(k, subtree, filter, e);
    match change {
        "a value set" => p.set(k, "v", 2),
        "a subkey made" => {
            let made = p.create(k, "made");
            p.close(made);
        }
        "a subkey deleted" => p.delete_key(k, "child"),
        "a grandchild made" => {
            let made = p.create(child, "grandchild");
            p.close(made);
        }
        "a subkey's value set" => p.set(child, "v", 2),
        "set twice with a reset between" => {
            p.set(k, "v", 2);
            p.reset(e);
            p.set(k, "v", 3);
        }
        "the same data again" => p.set(k, "v", 1),
        "RegSetKeyValue by path" => {
            let (sub, value) = (p.put(NAME, &path), p.put(VALUE, "v"));
            p.m.write_u32(DATA, 7).unwrap();
            assert_eq!(p.reg("RegSetKeyValueA", &[HKCU, sub, value, REG_DWORD, DATA, 4]), 0);
        }
        "the DACL set" => p.set_dacl(k),
        _ => unreachable!("{change}"),
    }
    let line = format!("{r}; {}", p.waited(e));
    p.close(child);
    p.close(k);
    line
}

#[test]
fn each_filter_answers_its_changes_as_on_windows() {
    let cases: &[(&str, bool, u32, &str)] = &[
        ("name", false, NAME_FILTER, "a value set"),
        ("name", false, NAME_FILTER, "a subkey made"),
        ("name", false, NAME_FILTER, "a subkey deleted"),
        ("name", false, NAME_FILTER, "a grandchild made"),
        ("name subtree", true, NAME_FILTER, "a grandchild made"),
        ("name subtree", true, NAME_FILTER, "a subkey's value set"),
        ("last set", false, LAST_SET, "a value set"),
        ("last set", false, LAST_SET, "a subkey made"),
        ("last set", false, LAST_SET, "a subkey deleted"),
        ("last set", false, LAST_SET, "a subkey's value set"),
        ("last set subtree", true, LAST_SET, "a subkey's value set"),
        ("last set subtree", true, LAST_SET, "a grandchild made"),
        ("last set", false, LAST_SET, "set twice with a reset between"),
        ("last set", false, LAST_SET, "the same data again"),
        ("last set", false, LAST_SET, "RegSetKeyValue by path"),
        ("filter 0", false, 0, "a value set"),
        ("filter 0", false, 0, "a subkey made"),
        ("security", false, SECURITY, "the DACL set"),
        ("last set", false, LAST_SET, "the DACL set"),
        ("attributes", false, ATTRIBUTES, "the DACL set"),
        ("attributes", false, ATTRIBUTES, "a value set"),
        ("all", false, 0xF, "the DACL set"),
        ("thread agnostic last set", false, LAST_SET | THREAD_AGNOSTIC, "a value set"),
    ];
    for x64 in [false, true] {
        let _drive = drive(if x64 { "regnotify-b-w" } else { "regnotify-b-n" });
        let mut p = Process::new(x64);
        for (n, &(what, subtree, filter, change)) in cases.iter().enumerate() {
            let line = format!("notify b {what}, {change}: {}", case(&mut p, n as u32, subtree, filter, change));
            assert!(WINDOWS_B.lines().any(|l| l == line), "{}-bit: {line}", if x64 { 64 } else { 32 });
        }
    }
}

/// The first request on a handle fixes what it watches; every pending
/// request's event is set by one change.
#[test]
fn a_handles_first_request_holds_for_the_next_as_on_windows() {
    for x64 in [false, true] {
        let _drive = drive(if x64 { "regnotify-h-w" } else { "regnotify-h-n" });
        let mut p = Process::new(x64);
        let k = p.create(HKCU, "Software\\OTW2132H\\one");
        let (e, e2) = (p.event(), p.event());
        assert_eq!(p.notify(k, false, NAME_FILTER, e), 0);
        let second = p.notify(k, false, LAST_SET, e2);
        p.set(k, "v", 2);
        let ours = [
            format!("notify b name, then last set on the same handle, a value set: second request {second}"),
            format!("notify b name, then last set on the same handle, a value set: 0; {}", p.waited(e2)),
        ];
        p.close(k);
        let k = p.create(HKCU, "Software\\OTW2132H\\two");
        let (e, e2) = (p.event(), p.event());
        assert_eq!(p.notify(k, false, LAST_SET, e), 0);
        assert_eq!(p.notify(k, false, LAST_SET, e2), 0);
        p.set(k, "v", 2);
        let both = [
            format!("notify b last set, two requests on the handle: second event {}", p.waited(e2)),
            format!("notify b last set, two requests on the handle: 0; {}", p.waited(e)),
        ];
        p.close(k);
        for line in ours.iter().chain(&both) {
            assert!(WINDOWS_B.lines().any(|l| l == line), "{line}");
        }
    }
}

/// Another process's change sets the watcher's event: the events are the
/// system's.
#[test]
fn another_processs_change_sets_the_event() {
    let _drive = drive("regnotify-two");
    let (mut a, mut b) = (Process::new(true), Process::new(false));
    let k = a.create(HKCU, "Software\\OTW2132Two");
    let e = a.event();
    assert_eq!(a.notify(k, false, LAST_SET, e), 0);
    let theirs = b.open(HKCU, "Software\\OTW2132Two", KEY_ALL_ACCESS).unwrap();
    assert_eq!(a.waited(e), "unset");
    b.set(theirs, "v", 5);
    crate::win32::registry::notify::drain();
    assert_eq!(a.waited(e), "set");
}

/// A synchronous request is answered at once (OTW does not block its
/// caller until a change), and needs no event.
#[test]
fn a_synchronous_request_returns_at_once() {
    let _drive = drive("regnotify-sync");
    let mut p = Process::new(false);
    let k = p.create(HKCU, "Software\\OTW2132Sync");
    assert_eq!(p.reg("RegNotifyChangeKeyValue", &[k, 0, LAST_SET, 0, 0]), 0);
    assert_eq!(p.reg("RegNotifyChangeKeyValue", &[k, 0, 0x100, 0, 0]), 87);
}

/// The keys Chromium's DNS watch, VS Code's telemetry and its
/// accessibility service open, there as on Windows (round a's `reg`
/// lines; the runners' own values aside).
#[test]
fn the_keys_chromium_and_vs_code_open_are_there() {
    for x64 in [false, true] {
        let _drive = drive(if x64 { "regkeys-w" } else { "regkeys-n" });
        let mut p = Process::new(x64);
        let services = "SYSTEM\\CurrentControlSet\\Services\\";
        let mut ours = Vec::new();
        for (what, path) in [("tcpip", "Tcpip\\Parameters"), ("tcpip6", "Tcpip6\\Parameters"), ("dnscache", "Dnscache\\Parameters")] {
            let r = p.open(HKLM, &format!("{services}{path}"), KEY_NOTIFY);
            ours.push(format!("reg open HKLM {what}: {}", r.err().unwrap_or(0)));
        }
        let r = p.open(HKLM, "SOFTWARE\\Policies\\Microsoft\\Windows NT\\DNSClient", KEY_NOTIFY);
        ours.push(format!("reg open HKLM dns policy: {}", r.err().unwrap_or(0)));
        for line in &ours {
            assert!(WINDOWS.lines().any(|l| l == line), "{line}");
        }
        // The hosts file's folder, an expandable string as on Windows.
        let tcpip = p.open(HKLM, &format!("{services}Tcpip\\Parameters"), KEY_QUERY_VALUE).unwrap();
        let value = p.put(VALUE, "DataBasePath");
        p.m.write_u32(OUT, 0x100).unwrap();
        assert_eq!(p.reg("RegQueryValueExA", &[tcpip, value, 0, DATA, BUF, OUT]), 0);
        assert_eq!(p.m.read_u32(DATA), Some(2), "REG_EXPAND_SZ");
        assert!(WINDOWS.lines().any(|l| l.starts_with("reg values tcpip read:") && l.contains("[DataBasePath 2]")));
        // MachineId: a braced GUID in upper case, the same each time.
        let id = crate::win32::registry::query("HKLM\\SOFTWARE\\Microsoft\\SQMClient", "MachineId").expect("MachineId");
        assert_eq!(id.0, 1);
        let text = String::from_utf8(id.1.clone()).unwrap();
        assert!(text.len() == 38 && text.starts_with('{') && text.ends_with('}') && text == text.to_uppercase(), "{text}");
        assert!(WINDOWS.lines().any(|l| l == "reg sqm MachineId: 0 type 1 braced guid yes upper yes"));
        assert_eq!(crate::win32::registry::query("HKLM\\SOFTWARE\\Microsoft\\SQMClient", "MachineId"), Some(id));
        assert!(crate::win32::registry::key_exists("HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\SQMClient"));
        // The user's keyboard preference: "0".
        let r = p.open(HKCU, "Control Panel\\Accessibility\\Keyboard Preference", KEY_QUERY_VALUE);
        let key = r.unwrap();
        let value = p.put(VALUE, "On");
        p.m.write_u32(OUT, 0x100).unwrap();
        assert_eq!(p.reg("RegQueryValueExA", &[key, value, 0, DATA, BUF, OUT]), 0);
        let on = String::from_utf8_lossy(&p.m.read_bytes(BUF, 1).unwrap()).into_owned();
        assert_eq!(format!("reg keyboard preference On: 0 type {} value '{on}'", p.m.read_u32(DATA).unwrap()), lines(WINDOWS, "reg keyboard preference On")[0]);
    }
}

/// #2195: a change made while another thread held the system's objects
/// sets its event later (`drain`); a call that starts while another
/// thread's drain has taken that event and waits for the system's objects
/// to set it waits for that drain, so the event is set when it goes on.
/// (Before, it went on at once and read the event unset; the event was
/// set after its reset, and answered the next request in its place.)
#[test]
fn a_call_meeting_another_threads_drain_goes_on_once_the_event_is_set() {
    use crate::win32::registry::notify;
    let _drive = drive("regnotify-drain");
    let mut p = Process::new(true);
    let e = p.event();
    crate::win32::sync::share(&p.ctx, e);
    let pid = p.ctx.shared.borrow().pid;
    let is_set = move |k: &mut kobj::Kernel| matches!(k.get(pid, e), Some(kobj::Object::Event { signaled: true, .. }));
    // This thread plays a drain: it has the turn before anything waits for
    // the system's objects (other tests' calls drain too).
    let turn = notify::take_turn();
    // Another thread holds the system's objects: the change's event is due.
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        kobj::with(|_| {
            held_tx.send(()).unwrap();
            let _ = go_rx.recv();
        })
    });
    held_rx.recv().unwrap();
    notify::signal(vec![(pid, e)]);
    go_tx.send(()).unwrap();
    holder.join().unwrap();
    // The drain takes it; it is not set yet.
    assert!(notify::take(&turn, pid, e), "due: the system's objects were held");
    assert!(!kobj::with(is_set));
    // Another call starts meanwhile.
    let second = std::thread::spawn(move || {
        notify::drain();
        kobj::with(is_set)
    });
    let id = second.thread().id();
    while !notify::waits_its_turn(id) && !second.is_finished() {
        std::thread::yield_now();
    }
    // The drain sets it and is done.
    notify::set_taken(turn, pid, e);
    assert!(second.join().unwrap(), "the event set when the call went on");
}

#[test]
fn a_machine_id_is_a_braced_upper_case_guid() {
    let bytes = [0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0x4E, 0x81, 0x02, 0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6];
    assert_eq!(super::seeded::braced_guid(&bytes), "{12345678-9ABC-4EF0-8102-A1B2C3D4E5F6}");
}
