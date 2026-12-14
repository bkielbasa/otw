//! The Task Scheduler's objects as Firefox's default browser agent drives
//! them (toolkit/mozapps/defaultagent/ScheduledTask.cpp and
//! ScheduledTaskRemove.cpp), from 64-bit and 32-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::store::tests::Drive;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// An argument: a slot, or a VARIANT (type, value) passed by value.
#[derive(Clone, Copy)]
enum Arg {
    P(u64),
    V(u16, u64),
}

use Arg::{P, V};

const EMPTY: Arg = V(0, 0);

struct Program {
    ctx: ApiContext,
    memory: Sparse,
    /// Where the next string or VARIANT goes.
    scratch: u32,
}

impl Program {
    fn new(ptr_size: u32) -> Self {
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
        ctx.builtin = std::rc::Rc::new(procs);
        Self { ctx, memory: Sparse::new(ptr_size), scratch: 0x0010_0000 }
    }

    fn x64(&self) -> bool {
        self.memory.ptr_size() == 8
    }

    fn take(&mut self, bytes: u32) -> u32 {
        let at = self.scratch;
        self.scratch += (bytes + 15) & !15;
        at
    }

    /// A BSTR of `text`.
    fn bstr(&mut self, text: &str) -> u64 {
        let units: Vec<u16> = text.encode_utf16().collect();
        let at = self.take(units.len() as u32 * 2 + 6);
        let _ = self.memory.write_u32(at, units.len() as u32 * 2);
        unicode::write_wide(&mut self.memory, at + 4, &units, true);
        u64::from(at + 4)
    }

    fn out(&mut self) -> u32 {
        let at = self.take(16);
        let _ = self.memory.write_u64(at, 0xDEAD_BEEF_DEAD_BEEF);
        at
    }

    fn ptr(&mut self, at: u32) -> u32 {
        self.memory.read_ptr(at).unwrap() as u32
    }

    fn text(&mut self, at: u32) -> String {
        let va = self.ptr(at);
        String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, va))
    }

    /// Call `method` of `object` with `args` (this first), as its caller
    /// passes them; the HRESULT. Checks the stack slots a 32-bit caller
    /// pops.
    fn call(&mut self, object: u32, method: &str, args: &[Arg]) -> u64 {
        let face = *self.ctx.shared.borrow().ext.get::<State>().faces.get(&object).expect("an object");
        let name = entry_name(face, method);
        let mut slots = vec![u64::from(object)];
        for &arg in args {
            match arg {
                P(value) => slots.push(value),
                V(vt, value) if self.x64() => {
                    let at = self.take(24);
                    let _ = self.memory.write_bytes(at, &vt.to_le_bytes());
                    let _ = self.memory.write_u64(at + 8, value);
                    slots.push(u64::from(at));
                }
                V(vt, value) => slots.extend([u64::from(vt), 0, value & 0xFFFF_FFFF, value >> 32]),
            }
        }
        let outcome = super::call(&self.ctx, &mut self.memory, &name, &slots).unwrap_or_else(|| panic!("{name}"));
        if !self.x64() {
            assert_eq!(outcome.arg_count, slots.len(), "{name}: the stack slots popped");
        }
        outcome.wide.unwrap()
    }

    /// An object a method gives through its last argument.
    fn get(&mut self, object: u32, method: &str, args: &[Arg]) -> u32 {
        let out = self.out();
        let mut all = args.to_vec();
        all.push(P(u64::from(out)));
        assert_eq!(self.call(object, method, &all), S_OK, "{method}");
        self.ptr(out)
    }

    fn put_text(&mut self, object: u32, method: &str, text: &str) {
        let value = self.bstr(text);
        assert_eq!(self.call(object, method, &[P(value)]), S_OK, "{method}");
    }

    fn get_text(&mut self, object: u32, method: &str) -> String {
        let out = self.out();
        assert_eq!(self.call(object, method, &[P(u64::from(out))]), S_OK, "{method}");
        self.text(out)
    }

    fn query(&mut self, object: u32, iid: &str) -> u32 {
        let at = self.take(16);
        let _ = self.memory.write_bytes(at, &guid_bytes(iid));
        self.get(object, "QueryInterface", &[P(u64::from(at))])
    }

    fn scheduler(&mut self) -> u32 {
        let out = self.out();
        let iid = guid_bytes("2FABA4C7-4DA9-4013-9697-20CC3FD40F85");
        assert_eq!(create(&self.ctx, &mut self.memory, &iid, out), S_OK as u32);
        let service = self.ptr(out);
        assert_eq!(self.call(service, "Connect", &[EMPTY, EMPTY, EMPTY, EMPTY]), S_OK);
        service
    }

    /// Firefox's RegisterTask.
    fn register_firefox_task(&mut self, token: &str) -> u64 {
        let service = self.scheduler();
        let root_name = self.bstr("\\");
        let root = self.get(service, "GetFolder", &[P(root_name)]);
        let vendor = self.bstr("Mozilla");
        let out = self.out();
        let folder = if self.call(root, "GetFolder", &[P(vendor), P(u64::from(out))]) == S_OK {
            self.ptr(out)
        } else {
            let out = self.out();
            assert_eq!(self.call(root, "CreateFolder", &[P(vendor), EMPTY, P(u64::from(out))]), S_OK);
            self.ptr(out)
        };
        let task = self.get(service, "NewTask", &[P(0)]);
        let registration = self.get(task, "get_RegistrationInfo", &[]);
        self.put_text(registration, "put_Description", "The Default Browser Agent task checks when the default changes from Firefox to another browser.");
        let settings = self.get(task, "get_Settings", &[]);
        assert_eq!(self.call(settings, "put_DisallowStartIfOnBatteries", &[P(0)]), S_OK);
        assert_eq!(self.call(settings, "put_MultipleInstances", &[P(2)]), S_OK);
        assert_eq!(self.call(settings, "put_StartWhenAvailable", &[P(0xFFFF)]), S_OK);
        assert_eq!(self.call(settings, "put_StopIfGoingOnBatteries", &[P(0)]), S_OK);
        self.put_text(settings, "put_ExecutionTimeLimit", "PT12H5M");
        let registration = self.get(task, "get_RegistrationInfo", &[]);
        self.put_text(registration, "put_Author", "Mozilla");
        let triggers = self.get(task, "get_Triggers", &[]);
        let trigger = self.get(triggers, "Create", &[P(u64::from(task::DAILY))]);
        let daily = self.query(trigger, "126C5CD8-B288-41D5-8DBF-E491446ADC5C");
        self.put_text(daily, "put_StartBoundary", "2026-12-05T09:59:00Z");
        assert_eq!(self.call(daily, "put_DaysInterval", &[P(1)]), S_OK);
        let actions = self.get(task, "get_Actions", &[]);
        let action = self.get(actions, "Create", &[P(0)]);
        let exec = self.query(action, "4C3D624D-FD6B-49A3-B9B7-09CB3CD3F047");
        self.put_text(exec, "put_Path", "C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe");
        self.put_text(exec, "put_Arguments", &format!("do-task \"{token}\""));
        let name = self.bstr(&format!("Firefox Default Browser Agent {token}"));
        let out = self.out();
        // TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN.
        self.call(folder, "RegisterTaskDefinition", &[P(name), P(u64::from(task)), P(6), EMPTY, EMPTY, P(3), EMPTY, P(u64::from(out))])
    }

    /// Firefox's RemoveTasks for all of an installation's tasks.
    fn remove_firefox_tasks(&mut self, token: &str) -> u64 {
        let service = self.scheduler();
        let vendor = self.bstr("Mozilla");
        let out = self.out();
        let hr = self.call(service, "GetFolder", &[P(vendor), P(u64::from(out))]);
        if hr == NOT_FOUND {
            return S_OK;
        }
        assert_eq!(hr, S_OK);
        let folder = self.ptr(out);
        let tasks = self.get(folder, "GetTasks", &[P(1)]);
        let out = self.out();
        assert_eq!(self.call(tasks, "get_Count", &[P(u64::from(out))]), S_OK);
        let count = self.memory.read_u32(out).unwrap();
        let mut skipped = false;
        for i in 0..count {
            // VT_I4 index from 1.
            let task = self.get(tasks, "get_Item", &[V(3, u64::from(i + 1))]);
            let out = self.out();
            assert_eq!(self.call(task, "get_Name", &[P(u64::from(out))]), S_OK);
            let name = self.text(out);
            if !name.ends_with(token) {
                skipped = true;
                continue;
            }
            let name = self.bstr(&name);
            assert_eq!(self.call(folder, "DeleteTask", &[P(name), P(0)]), S_OK);
        }
        if !skipped {
            let root_name = self.bstr("\\");
            let root = self.get(service, "GetFolder", &[P(root_name)]);
            return self.call(root, "DeleteFolder", &[P(vendor), P(0)]);
        }
        S_OK
    }
}

fn firefox_registers_and_removes_its_task(ptr_size: u32) {
    let drive = Drive::new(&format!("firefox-{ptr_size}"));
    let mut program = Program::new(ptr_size);
    // Nothing yet: RemoveTasks finds no folder.
    assert_eq!(program.remove_firefox_tasks("308046B0AF4A39CB"), S_OK);
    assert_eq!(program.register_firefox_task("308046B0AF4A39CB"), S_OK);
    // On drive C:, where Windows keeps it.
    let _ = &drive;
    let file = crate::win32::crt::host_path(b"C:\\Windows\\System32\\Tasks\\Mozilla\\Firefox Default Browser Agent 308046B0AF4A39CB").unwrap();
    let xml = crate::win32::xml::decode(&std::fs::read(&file).expect("the task file"));
    assert!(xml.contains("<Command>C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe</Command>"), "{xml}");
    assert!(xml.contains("<StartBoundary>2026-12-05T09:59:00Z</StartBoundary>"));
    assert!(xml.contains("<DaysInterval>1</DaysInterval>"));
    assert!(xml.contains("<StartWhenAvailable>true</StartWhenAvailable>"));
    assert!(xml.contains("<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>"));
    assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
    assert!(xml.contains("<ExecutionTimeLimit>PT12H5M</ExecutionTimeLimit>"));
    assert!(xml.contains("<Author>Mozilla</Author>"));
    assert!(xml.contains("<URI>\\Mozilla\\Firefox Default Browser Agent 308046B0AF4A39CB</URI>"));
    assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
    let sid = program.ctx.shared.borrow().token.user.sid.to_string();
    assert!(xml.contains(&format!("<UserId>{sid}</UserId>")), "the user who registered it");
    // Registering again (Firefox's UpdateTask: RemoveTasks, RegisterTask).
    assert_eq!(program.register_firefox_task("308046B0AF4A39CB"), S_OK);
    // Another installation's task stays when this one's go.
    assert_eq!(program.register_firefox_task("E7CF176E110C211B"), S_OK);
    assert_eq!(program.remove_firefox_tasks("308046B0AF4A39CB"), S_OK);
    assert!(!file.exists());
    assert!(file.with_file_name("Firefox Default Browser Agent E7CF176E110C211B").exists());
    // The last one: the folder goes with it.
    assert_eq!(program.remove_firefox_tasks("E7CF176E110C211B"), S_OK);
    assert!(!file.parent().unwrap().exists());
}

#[test]
fn firefox_registers_and_removes_its_task_64_bit() {
    firefox_registers_and_removes_its_task(8);
}

#[test]
fn firefox_registers_and_removes_its_task_32_bit() {
    firefox_registers_and_removes_its_task(4);
}

#[test]
fn vtables_are_in_taskschd_h_order() {
    // Slots after IDispatch's seven.
    for (face, slot, method) in [
        (Face::Service, 7, "GetFolder"),
        (Face::Service, 10, "Connect"),
        (Face::Folder, 11, "CreateFolder"),
        (Face::Folder, 17, "RegisterTaskDefinition"),
        (Face::Definition, 17, "get_Actions"),
        (Face::Settings, 22, "put_StartWhenAvailable"),
        (Face::Settings, 28, "put_ExecutionTimeLimit"),
        (Face::Settings, 46, "put_NetworkSettings"),
        (Face::Trigger(task::DAILY), 15, "put_StartBoundary"),
        (Face::Trigger(task::DAILY), 21, "put_DaysInterval"),
        (Face::Trigger(task::LOGON), 23, "put_UserId"),
        (Face::Triggers, 10, "Create"),
        (Face::Actions, 12, "Create"),
        (Face::Exec, 9, "get_Type"),
        (Face::Exec, 13, "put_Arguments"),
        (Face::RegInfo, 10, "put_Author"),
        (Face::RegInfo, 22, "put_SecurityDescriptor"),
        (Face::Principal, 14, "put_LogonType"),
        (Face::Task, 19, "get_Definition"),
        (Face::Tasks, 8, "get_Item"),
    ] {
        assert_eq!(methods(face)[slot].0, method, "{face:?} slot {slot}");
    }
    assert_eq!(methods(Face::Settings).len(), 47);
    assert_eq!(methods(Face::Task).len(), 25);
    assert_eq!(methods(Face::Trigger(task::WEEKLY)).len(), 26);
    // 32-bit stack slots: VARIANTs by value take four.
    assert_eq!(arg_count32("TS_Service_Connect"), Some(17));
    assert_eq!(arg_count32("TS_Folder_RegisterTaskDefinition"), Some(18));
    assert_eq!(arg_count32("TS_Tasks_get_Item"), Some(6));
    assert_eq!(arg_count("TS_Folder_RegisterTaskDefinition"), Some(9));
    assert_eq!(arg_count("TS_Nothing_get_Item"), None);
}

#[test]
fn a_folder_must_be_connected_to_and_there() {
    let _drive = Drive::new("connect");
    let mut program = Program::new(8);
    let out = program.out();
    assert_eq!(create(&program.ctx, &mut program.memory, &guid_bytes("00000001-0000-0000-C000-000000000046"), out), E_NOINTERFACE as u32);
    assert_eq!(create(&program.ctx, &mut program.memory, &guid_bytes(IDISPATCH), out), S_OK as u32);
    let service = program.ptr(out);
    let root = program.bstr("\\");
    let out = program.out();
    assert_eq!(program.call(service, "GetFolder", &[P(root), P(u64::from(out))]), ONLY_IF_CONNECTED);
    assert_eq!(program.call(service, "Connect", &[EMPTY, EMPTY, EMPTY, EMPTY]), S_OK);
    let folder = program.get(service, "GetFolder", &[P(root)]);
    assert_eq!(program.get_text(folder, "get_Path"), "\\");
    assert_eq!(program.get_text(folder, "get_Name"), "\\");
    let missing = program.bstr("Mozilla");
    assert_eq!(program.call(service, "GetFolder", &[P(missing), P(u64::from(out))]), NOT_FOUND);
    assert_eq!(program.call(folder, "GetTask", &[P(missing), P(u64::from(out))]), NOT_FOUND);
    // An existing folder: ALREADY_EXISTS, and the out pointer untouched.
    let made = program.get(folder, "CreateFolder", &[P(missing), EMPTY]);
    assert_eq!(program.get_text(made, "get_Path"), "\\Mozilla");
    let untouched = program.out();
    assert_eq!(program.call(folder, "CreateFolder", &[P(missing), EMPTY, P(u64::from(untouched))]), ALREADY_EXISTS);
    assert_eq!(program.memory.read_u64(untouched), Some(0xDEAD_BEEF_DEAD_BEEF));
    let folders = program.get(folder, "GetFolders", &[P(0)]);
    let out = program.out();
    assert_eq!(program.call(folders, "get_Count", &[P(u64::from(out))]), S_OK);
    assert_eq!(program.memory.read_u32(out), Some(1));
    let by_name = program.bstr("mozilla");
    let found = program.get(folders, "get_Item", &[V(8, by_name)]);
    assert_eq!(program.get_text(found, "get_Name"), "Mozilla");
    // A task needs an action.
    let task = program.get(service, "NewTask", &[P(0)]);
    let name = program.bstr("Empty");
    assert_eq!(program.call(made, "RegisterTaskDefinition", &[P(name), P(u64::from(task)), P(6), EMPTY, EMPTY, P(3), EMPTY, P(0)]), MISSING_NODE);
}

#[test]
fn a_registered_task_reads_back_and_can_be_changed() {
    let _drive = Drive::new("registered");
    let mut program = Program::new(4);
    let service = program.scheduler();
    let root_name = program.bstr("\\");
    let root = program.get(service, "GetFolder", &[P(root_name)]);
    // From XML, as schtasks /XML and RegisterTask take it; for a named user.
    let xml = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
        <Triggers><LogonTrigger><Delay>PT1M</Delay></LogonTrigger></Triggers>\
        <Actions Context=\"Author\"><Exec><Command>%windir%\\notepad.exe</Command></Exec></Actions></Task>";
    let xml = program.bstr(xml);
    let name = program.bstr("Notes at logon");
    let user = program.bstr("OTW\\Bob");
    let registered = program.get(root, "RegisterTask", &[P(name), P(xml), P(6), V(8, user), EMPTY, P(3), EMPTY]);
    assert_eq!(program.get_text(registered, "get_Path"), "\\Notes at logon");
    let out = program.out();
    assert_eq!(program.call(registered, "get_State", &[P(u64::from(out))]), S_OK);
    assert_eq!(program.memory.read_u32(out), Some(3), "ready");
    assert_eq!(program.call(registered, "get_LastRunTime", &[P(u64::from(out))]), HAS_NOT_RUN);
    // Create only: it is there already.
    assert_eq!(program.call(root, "RegisterTask", &[P(name), P(xml), P(2), EMPTY, EMPTY, P(3), EMPTY, P(0)]), ALREADY_EXISTS);
    // Its definition, its trigger.
    let def = program.get(registered, "get_Definition", &[]);
    let principal = program.get(def, "get_Principal", &[]);
    assert_eq!(program.get_text(principal, "get_UserId"), "OTW\\Bob");
    let triggers = program.get(def, "get_Triggers", &[]);
    let trigger = program.get(triggers, "get_Item", &[P(1)]);
    let out = program.out();
    assert_eq!(program.call(trigger, "get_Type", &[P(u64::from(out))]), S_OK);
    assert_eq!(program.memory.read_u32(out), Some(task::LOGON));
    let logon = program.query(trigger, "72DADE38-FAE4-4B3E-BAF4-5D009AF02B1C");
    assert_eq!(program.get_text(logon, "get_Delay"), "PT1M");
    let out = program.out();
    assert_eq!(program.call(logon, "get_Enabled", &[P(u64::from(out))]), S_OK);
    assert_eq!(program.memory.read_bytes(out, 2), Some(vec![0xFF, 0xFF]), "VARIANT_TRUE, 16 bits");
    // Not a daily trigger.
    let at = program.take(16);
    let _ = program.memory.write_bytes(at, &guid_bytes("126C5CD8-B288-41D5-8DBF-E491446ADC5C"));
    let out = program.out();
    assert_eq!(program.call(trigger, "QueryInterface", &[P(u64::from(at)), P(u64::from(out))]), E_NOINTERFACE);
    // Disabled, then the XML says so.
    assert_eq!(program.call(registered, "put_Enabled", &[P(0)]), S_OK);
    let text = program.get_text(registered, "get_Xml");
    assert!(text.contains("<Enabled>false</Enabled>"), "{text}");
    // Settings' defaults and the repetition pattern.
    let settings = program.get(def, "get_Settings", &[]);
    assert_eq!(program.get_text(settings, "get_ExecutionTimeLimit"), "PT72H");
    let idle = program.get(settings, "get_IdleSettings", &[]);
    assert_eq!(program.get_text(idle, "get_WaitTimeout"), "PT1H");
    let repetition = program.get(trigger, "get_Repetition", &[]);
    program.put_text(repetition, "put_Interval", "PT5M");
    assert_eq!(program.get_text(repetition, "get_Interval"), "PT5M");
    let xml = program.get_text(def, "get_XmlText");
    assert!(xml.contains("<Repetition>\r\n        <Interval>PT5M</Interval>"), "{xml}");
    // Run: the session starts it.
    assert_eq!(program.call(registered, "Run", &[EMPTY, P(0)]), S_OK);
    assert_eq!(runner::Runner::new().tick(Some(("Bob".into(), "S-1-5-21-9".into())), 100).len(), 0, "disabled: not run");
    // Deleted.
    assert_eq!(program.call(root, "DeleteTask", &[P(name), P(0)]), S_OK);
    assert_eq!(program.call(root, "DeleteTask", &[P(name), P(0)]), NOT_FOUND);
}
