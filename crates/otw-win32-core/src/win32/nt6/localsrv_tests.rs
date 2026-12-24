//! Out-of-process activation between the test's processes (#1793), each
//! an `apartment_world::World` with a process ID of its own, against what
//! Windows does (com1622.c round `ls`, the `ls` lines of
//! `testdata/com1793-windows.txt`). A server's start is the test's
//! launcher's: it hands out a process ID and starts nothing; the test
//! plays that process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::win32::nt6::apartment_world::{iid, World, FACTORY, OUT, OUT2, PERSIST};

const WINDOWS: &str = include_str!("testdata/com1793-windows.txt");

fn windows(prefix: &str) -> &'static str {
    WINDOWS.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"))
}

const CLSID_AT: u64 = 0xC00;
const LOCAL: u64 = CLSCTX_LOCAL_SERVER as u64;

/// A drive C: of the test's own (its registry with it), the server's
/// program on it.
struct Drive(std::path::PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn drive(tag: &str) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-localsrv-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Srv1793")).unwrap();
    std::fs::create_dir_all(root.join("WINDOWS/SYSTEM32")).unwrap();
    std::fs::write(root.join("Srv1793/srv.exe"), b"MZ").unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

/// The test's class: {17931793-1793-1793-1793-17931793CCnn}.
fn clsid(n: u8) -> [u8; 16] {
    [0x93, 0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0x17, 0x17, 0x93, 0x17, 0x93, 0x17, 0x93, 0xCC, n]
}

fn key(n: u8) -> String {
    format!("HKEY_CLASSES_ROOT\\CLSID\\{}", crate::win32::shell::guid_text(&clsid(n)))
}

/// `n`'s LocalServer32.
fn local_server(n: u8, line: &str) {
    crate::win32::registry::set_string(&format!("{}\\LocalServer32", key(n)), "", line.as_bytes());
}

/// What the launcher was asked to start: (program, command line,
/// directory, its process ID).
#[derive(Default)]
struct Starter {
    started: RefCell<Vec<(String, String, String, u32)>>,
}

impl crate::win32::Launcher for Starter {
    fn start(&self, _parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: crate::win32::LaunchOptions) -> Result<u32, String> {
        assert!(options.standalone && !options.service);
        let pid = kobj::with(|k| k.new_pid(0, false));
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        self.started.borrow_mut().push((text(path), text(command_line), text(directory), pid));
        Ok(pid)
    }
}

/// A process of the test: its own ID, its thread 1 a single-threaded
/// apartment with a channel window.
fn process() -> World {
    let mut w = World::new(8);
    let pid = kobj::with(|k| k.new_pid(0, false));
    w.ctx.shared.borrow_mut().pid = pid;
    w.with_channel_window();
    w.apartment(1, true);
    w
}

fn pid_of(w: &World) -> u32 {
    w.ctx.shared.borrow().pid
}

/// A client that may start servers, its class `n` in memory.
fn client(n: u8) -> (World, Rc<Starter>) {
    let mut w = process();
    let starter = Rc::new(Starter::default());
    let launcher: Rc<dyn crate::win32::Launcher> = starter.clone();
    w.ctx.shared.borrow_mut().launcher = crate::win32::LauncherSlot(Some(launcher));
    w.memory.write_bytes(CLSID_AT as u32, &clsid(n)).unwrap();
    (w, starter)
}

/// The server's class factory: CreateInstance makes a new object and
/// gives it as asked (counting the objects made).
fn factory(w: &mut World, kind: u64, slot: u64, args: &[u64]) -> Option<u64> {
    if (kind, slot) != (FACTORY, 3) {
        return None;
    }
    *w.seen.entry("created").or_insert(0) += 1;
    let made = w.object();
    let hr = w.query(made, args[2], args[3]);
    w.objects.get_mut(&made).unwrap().refs -= 1;
    Some(hr)
}

/// A server process (`pid`: the one started for it, else its own), its
/// class object for class `n` registered with `context` and `flags`: the
/// factory object and the cookie.
fn server(pid: Option<u32>, n: u8, context: u64, flags: u64) -> (World, u64, u64) {
    let mut w = process();
    if let Some(pid) = pid {
        w.ctx.shared.borrow_mut().pid = pid;
    }
    w.hook = Some(factory);
    w.memory.write_bytes(CLSID_AT as u32, &clsid(n)).unwrap();
    let object = w.object();
    let face = w.face(object, FACTORY);
    assert_eq!(co(&mut w, "CoRegisterClassObject", &[CLSID_AT, face, context, flags, OUT2]), 0);
    let cookie = u64::from(w.memory.read_u32(OUT2 as u32).unwrap());
    (w, object, cookie)
}

/// One of COM's functions (`com`) of the running thread.
fn co(w: &mut World, name: &str, args: &[u64]) -> u64 {
    let ctx = w.ctx.clone();
    let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    u64::from(crate::win32::x64::with_whole(&ctx, args, || crate::win32::com::dispatch(&ctx, w, name, &narrow)).unwrap().value)
}

fn create(w: &mut World, context: u64) -> u64 {
    co(w, "CoCreateInstance", &[CLSID_AT, 0, context, iid("persist"), OUT])
}

/// An activation that waits for `server`'s apartment: made (off the CPU
/// waiting), carried out there, made again.
fn across(client: &mut World, server: &mut World, context: u64) -> u64 {
    create(client, context);
    server.pump(1);
    create(client, context)
}

/// The process the proxy at OUT calls into.
fn served(w: &mut World) -> Option<u32> {
    let p = w.get(OUT);
    proxy::get(&w.ctx, p).and_then(|p| p.remote).map(|r| r.pid)
}

use super::super::proxy;

#[test]
fn a_class_with_no_server_that_is_there_is_not_registered_and_nothing_starts() {
    for line in ["ls unregistered ", "ls missing ", "ls empty ", "ls inproc-only "] {
        assert!(windows(line).contains("hr=80040154 out=null started=0"), "{line}");
    }
    let _drive = drive("none");
    local_server(2, "\"C:\\Nope1793\\nope.exe\" ls-server multi");
    crate::win32::registry::set_string(&format!("{}\\LocalServer32", key(3)), "", b"");
    local_server(4, "\"C:\\Srv1793\\srv.exe\" ls-server multi");
    for (n, context) in [(1, LOCAL), (2, LOCAL), (3, LOCAL), (4, u64::from(CLSCTX_INPROC_SERVER))] {
        let (mut w, starter) = client(n);
        w.put(OUT, 0x1234);
        assert_eq!(create(&mut w, context), REGDB_E_CLASSNOTREG, "class {n}");
        assert_eq!(w.get(OUT), 0);
        assert!(starter.started.borrow().is_empty());
    }
}

#[test]
fn a_server_is_started_with_embedding_as_the_client_and_its_object_made_there() {
    let line = windows("ls start ");
    assert!(line.contains("hr=00000000 out=set started=1") && line.contains("kind=proxy quoted=1 line=[ls-server multi -Embedding] elevated=1 level=3000"), "{line}");
    assert!(windows("ls server s0 ").contains("cwd=[C:\\Windows\\system32]"));
    assert!(windows("ls again ").contains("started=0") && windows("ls again ").contains("served=s0 kind=proxy creates=2"));
    let _drive = drive("start");
    local_server(5, "\"C:\\Srv1793\\srv.exe\" ls-server multi");
    let (mut w, starter) = client(5);
    // Not running: started, the client waiting for it to register.
    assert_eq!(create(&mut w, LOCAL), 0);
    let started = starter.started.borrow()[0].clone();
    assert_eq!((started.0.as_str(), started.1.as_str(), started.2.as_str()), ("C:\\Srv1793\\srv.exe", "\"C:\\Srv1793\\srv.exe\" ls-server multi -Embedding", "C:\\WINDOWS\\SYSTEM32"));
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(starter.started.borrow().len(), 1, "started once");
    // It registers: the object is made there, the client has a proxy.
    let (mut s, _, _) = server(Some(started.3), 5, LOCAL, u64::from(REGCLS_MULTIPLEUSE));
    assert_eq!(across(&mut w, &mut s, LOCAL), 0);
    assert_eq!(served(&mut w), Some(started.3));
    assert_eq!(s.seen["created"], 1);
    // Again: the same server, nothing started.
    assert_eq!(across(&mut w, &mut s, LOCAL), 0);
    assert_eq!((served(&mut w), s.seen["created"], starter.started.borrow().len()), (Some(started.3), 2, 1));
    // CLSCTX_ALL with no in-process server: the same.
    assert!(windows("ls all ").contains("started=0") && windows("ls all ").contains("served=s0 kind=proxy"));
    assert_eq!(across(&mut w, &mut s, 0x17), 0);
    assert_eq!(served(&mut w), Some(started.3));
}

#[test]
fn an_unquoted_command_line_starts_its_program() {
    assert!(windows("ls unquoted ").contains("started=1") && windows("ls unquoted ").contains("quoted=0 line=[ls-server unq -Embedding]"));
    let _drive = drive("unquoted");
    local_server(6, "C:\\Srv1793\\srv.exe ls-server unq");
    let (mut w, starter) = client(6);
    assert_eq!(create(&mut w, LOCAL), 0);
    let started = starter.started.borrow()[0].clone();
    assert_eq!((started.0.as_str(), started.1.as_str()), ("C:\\Srv1793\\srv.exe", "C:\\Srv1793\\srv.exe ls-server unq -Embedding"));
}

#[test]
fn a_running_processs_class_object_is_had_without_a_start() {
    assert!(windows("ls running hr=").contains("started=0 took=short call=00000000 served=s1 kind=proxy"));
    let _drive = drive("running");
    local_server(7, "\"C:\\Srv1793\\srv.exe\" ls-server multi2");
    let (mut s, _, _) = server(None, 7, LOCAL, u64::from(REGCLS_MULTIPLEUSE));
    let (mut w, starter) = client(7);
    assert_eq!(across(&mut w, &mut s, LOCAL), 0);
    assert_eq!(served(&mut w), Some(pid_of(&s)));
    assert!(starter.started.borrow().is_empty());
}

#[test]
fn a_dead_servers_class_object_is_gone_and_another_server_starts() {
    assert!(windows("ls death ").contains("call=800706ba"));
    assert!(windows("ls after-death ").contains("hr=00000000 out=set started=1"));
    let _drive = drive("death");
    local_server(8, "\"C:\\Srv1793\\srv.exe\" ls-server multi2");
    let (s, _, _) = server(None, 8, LOCAL, u64::from(REGCLS_MULTIPLEUSE));
    kobj::end(pid_of(&s), 1);
    let (mut w, starter) = client(8);
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(starter.started.borrow().len(), 1);
}

#[test]
fn a_single_use_class_object_serves_one_activation() {
    assert!(windows("ls single-first ").contains("hr=00000000"));
    assert!(windows("ls single-second ").contains("hr=00000000 out=set started=1"));
    assert!(windows("ls server s3 ").contains("served=1") && windows("ls server s4 ").contains("served=1"));
    let _drive = drive("single");
    local_server(9, "\"C:\\Srv1793\\srv.exe\" ls-server single");
    let (mut s, _, _) = server(None, 9, LOCAL, u64::from(REGCLS_SINGLEUSE));
    let (mut w, starter) = client(9);
    assert_eq!(across(&mut w, &mut s, LOCAL), 0);
    assert_eq!((served(&mut w), starter.started.borrow().len()), (Some(pid_of(&s)), 0));
    // Had: the next activation starts another server.
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(starter.started.borrow().len(), 1);
    assert_eq!(s.seen["created"], 1);
}

#[test]
fn a_suspended_class_object_waits_for_co_resume_class_objects() {
    assert!(windows("ls suspended ").contains("hr=00000000 out=set started=1 took=seconds") && windows("ls suspended ").contains("resume=00000000"));
    let _drive = drive("suspended");
    local_server(10, "\"C:\\Srv1793\\srv.exe\" ls-server susp");
    let (mut w, starter) = client(10);
    assert_eq!(create(&mut w, LOCAL), 0);
    let pid = starter.started.borrow()[0].3;
    let (mut s, _, _) = server(Some(pid), 10, LOCAL, u64::from(REGCLS_MULTIPLEUSE | REGCLS_SUSPENDED));
    // Registered, suspended: still waiting, nothing asked of the server.
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(super::super::xcall::waiting(&s.ctx, 1), 0);
    assert_eq!(co(&mut s, "CoResumeClassObjects", &[]), 0);
    assert_eq!(across(&mut w, &mut s, LOCAL), 0);
    assert_eq!((served(&mut w), starter.started.borrow().len()), (Some(pid), 1));
}

#[test]
fn a_revoked_class_object_is_gone_its_objects_stay() {
    let line = windows("ls revoke ");
    assert!(line.contains("hr=00000000 old-call=00000000 served=s0"), "{line}");
    assert!(windows("ls after-revoke ").contains("started=1"));
    assert!(windows("ls self-inproc ").contains("revoke-unknown=00000000"));
    let _drive = drive("revoke");
    local_server(11, "\"C:\\Srv1793\\srv.exe\" ls-server multi");
    let (mut s, factory_object, cookie) = server(None, 11, LOCAL, u64::from(REGCLS_MULTIPLEUSE));
    let (mut w, starter) = client(11);
    assert_eq!(across(&mut w, &mut s, LOCAL), 0);
    let made = w.get(OUT);
    let held = s.refs(factory_object);
    // Revoked (and again, and a cookie never handed out: S_OK).
    assert_eq!(co(&mut s, "CoRevokeClassObject", &[cookie]), 0);
    assert_eq!(co(&mut s, "CoRevokeClassObject", &[cookie]), 0);
    assert_eq!(co(&mut s, "CoRevokeClassObject", &[0x7FFF_1793]), 0);
    // The table's reference and the registration's let go.
    assert_eq!(s.refs(factory_object), held - 2);
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(starter.started.borrow().len(), 1);
    // The object made before still answers there.
    assert!(proxy::get(&w.ctx, made).is_some_and(|p| p.remote.is_some()));
}

#[test]
fn the_wait_for_a_server_ends_after_90_seconds_or_30_once_it_ended() {
    assert!(windows("ls idle ").contains("hr=80080005 out=null started=1") && windows("ls idle ").contains("seconds=90"));
    assert!(windows("ls exit ").contains("hr=80080005 out=null started=1") && windows("ls exit ").contains("seconds=30"));
    let _drive = drive("wait");
    local_server(12, "\"C:\\Srv1793\\srv.exe\" ls-server idle");
    // A server that runs on, never registering.
    let (mut w, _) = client(12);
    assert_eq!(create(&mut w, LOCAL), 0);
    // (Halfway, then the rest: the test clock runs with the host's too.)
    crate::win32::clock::pass(WAIT_MS / 2);
    assert_eq!(create(&mut w, LOCAL), 0);
    crate::win32::clock::pass(WAIT_MS / 2);
    w.put(OUT, 0x1234);
    assert_eq!(create(&mut w, LOCAL), CO_E_SERVER_EXEC_FAILURE);
    assert_eq!(w.get(OUT), 0);
    // One that ended at once: 30 s.
    let (mut w, starter) = client(12);
    assert_eq!(create(&mut w, LOCAL), 0);
    kobj::end(starter.started.borrow()[0].3, 0);
    crate::win32::clock::pass(WAIT_ENDED_MS / 2);
    assert_eq!(create(&mut w, LOCAL), 0);
    crate::win32::clock::pass(WAIT_ENDED_MS / 2);
    assert_eq!(create(&mut w, LOCAL), CO_E_SERVER_EXEC_FAILURE);
    // The next activation starts another.
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(starter.started.borrow().len(), 2);
}

#[test]
fn a_servers_count_back_at_zero_stops_its_class_objects() {
    assert!(windows("ls stopped ").contains("hr=80080005 out=null started=1 took=short counts=10"));
    assert!(windows("ls stopped-again ").contains("hr=80080005 out=null started=1 took=short"));
    assert!(windows("ls self-inproc ").contains("addref=1,2 release=1,0"));
    let _drive = drive("stopped");
    local_server(13, "\"C:\\Srv1793\\srv.exe\" ls-server stop");
    let (mut w, starter) = client(13);
    assert_eq!(create(&mut w, LOCAL), 0);
    let pid = starter.started.borrow()[0].3;
    let (mut s, _, _) = server(Some(pid), 13, LOCAL, u64::from(REGCLS_MULTIPLEUSE));
    assert_eq!((co(&mut s, "CoAddRefServerProcess", &[]), co(&mut s, "CoReleaseServerProcess", &[])), (1, 0));
    assert_eq!(create(&mut w, LOCAL), CO_E_SERVER_EXEC_FAILURE);
    assert_eq!(s.seen.get("created"), None);
    // Another activation does not take it: another server is started.
    assert_eq!(create(&mut w, LOCAL), 0);
    assert_eq!(starter.started.borrow().len(), 2);
    let (mut t, _) = (process(), ());
    assert_eq!((co(&mut t, "CoAddRefServerProcess", &[]), co(&mut t, "CoAddRefServerProcess", &[])), (1, 2));
    assert_eq!((co(&mut t, "CoReleaseServerProcess", &[]), co(&mut t, "CoReleaseServerProcess", &[])), (1, 0));
}

#[test]
fn the_processs_own_registrations_serve_it_as_their_flags_say() {
    for (flavour, inproc, second) in [("multiple", "inproc=00000000 same=1", "hr=00000000"), ("separate", "inproc=80040154", "hr=00000000"), ("single", "inproc=80040154", "hr=80040154")] {
        let line = windows(&format!("ls self-{flavour} "));
        assert!(line.contains(inproc) && line.contains("served=self kind=obj") && line.contains(&format!("ls  {second}")), "{line}");
        assert!(line.contains("twice=00000000 revoke=00000000 revoke-again=00000000"));
    }
    assert!(windows("ls self-inproc ").contains("ls  hr=80040154"));
    let _drive = drive("self");
    for (flags, inproc_ok, second_ok) in [(REGCLS_MULTIPLEUSE, true, true), (REGCLS_MULTI_SEPARATE, false, true), (REGCLS_SINGLEUSE, false, false)] {
        let (mut w, object, cookie) = server(None, 14, LOCAL, u64::from(flags));
        let factory_face = w.face(object, FACTORY);
        // In the process: only a REGCLS_MULTIPLEUSE one, the object itself.
        let hr = co(&mut w, "CoGetClassObject", &[CLSID_AT, u64::from(CLSCTX_INPROC_SERVER), 0, iid("unknown"), OUT]);
        assert_eq!((hr == 0, hr == 0 && w.get(OUT) == object), (inproc_ok, inproc_ok), "flags {flags}");
        // CLSCTX_LOCAL_SERVER: the object it makes, no proxy; a single
        // use one once.
        assert_eq!(create(&mut w, LOCAL), 0);
        let made = w.get(OUT);
        assert!(proxy::get(&w.ctx, made).is_none());
        assert_eq!(create(&mut w, LOCAL) == 0, second_ok, "flags {flags}");
        // Registered twice: S_OK.
        assert_eq!(co(&mut w, "CoRegisterClassObject", &[CLSID_AT, factory_face, LOCAL, u64::from(flags), OUT2]), 0);
        let again = u64::from(w.memory.read_u32(OUT2 as u32).unwrap());
        assert_eq!((co(&mut w, "CoRevokeClassObject", &[again]), co(&mut w, "CoRevokeClassObject", &[cookie])), (0, 0));
    }
    // One for CLSCTX_INPROC_SERVER does not serve CLSCTX_LOCAL_SERVER.
    let (mut w, _, _) = server(None, 15, u64::from(CLSCTX_INPROC_SERVER), u64::from(REGCLS_MULTIPLEUSE));
    assert_eq!(create(&mut w, LOCAL), REGDB_E_CLASSNOTREG);
    let _ = PERSIST;
}

#[test]
fn co_get_class_object_out_of_the_process_gives_a_proxy_of_the_class_object() {
    assert!(windows("ls classobject ").contains("hr=00000000 started=0 kind=proxy create=00000000 lock=00000000 release=0"));
    let _drive = drive("classobject");
    local_server(16, "\"C:\\Srv1793\\srv.exe\" ls-server multi");
    let (mut s, _, _) = server(None, 16, LOCAL, u64::from(REGCLS_MULTIPLEUSE));
    let (mut w, _) = client(16);
    // IID_IClassFactory, {00000001-0000-0000-C000-000000000046}.
    let factory_iid = CLSID_AT + 0x40;
    w.memory.write_bytes(factory_iid as u32, &[1, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]).unwrap();
    let args = [CLSID_AT, LOCAL, 0, factory_iid, OUT];
    co(&mut w, "CoGetClassObject", &args);
    s.pump(1);
    assert_eq!(co(&mut w, "CoGetClassObject", &args), 0);
    let factory_proxy = w.get(OUT);
    assert_eq!(proxy::get(&w.ctx, factory_proxy).and_then(|p| p.remote).map(|r| r.pid), Some(pid_of(&s)));
    // CreateInstance through it: made there.
    let call = [factory_proxy, 0, iid("persist"), OUT2];
    w.outcome("OleProxy_3", &call);
    s.pump(1);
    assert_eq!(w.api("OleProxy_3", &call), 0);
    assert_eq!(s.seen["created"], 1);
    let made = w.get(OUT2);
    assert!(proxy::get(&w.ctx, made).is_some_and(|p| p.remote.is_some()));
    assert_eq!(w.api("OleProxy_2", &[factory_proxy]), 0);
}

#[test]
fn a_local_service_that_is_not_there_fails_before_local_server32() {
    assert!(windows("ls service ").contains("hr=80070424 out=null started=0"));
    assert!(windows("ls service-and-server ").contains("hr=80070424 out=null started=0"));
    let _drive = drive("service");
    let appid = "{17931793-1793-1793-1793-17931793CCA0}";
    crate::win32::registry::set_string(&key(17), "AppID", appid.as_bytes());
    crate::win32::registry::set_string(&format!("HKEY_CLASSES_ROOT\\AppID\\{appid}"), "LocalService", b"Nope1793");
    local_server(17, "\"C:\\Srv1793\\srv.exe\" ls-server multi");
    let (mut w, starter) = client(17);
    assert_eq!(create(&mut w, LOCAL), NO_SERVICE);
    assert!(starter.started.borrow().is_empty());
}
