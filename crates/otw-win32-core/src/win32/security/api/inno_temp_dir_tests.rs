//! Inno Setup's private temp folder (#1926): `CreateSafeDirectory`
//! (Inno Setup's `SetupLdrAndSetup.InstFunc.pas`) makes it with
//! `D:PAI(A;OICI;<rights>;;;<user SID>)(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)`,
//! the user's rights FRFX when CheckTokenMembership finds the token in
//! BUILTIN\Administrators (`IsAdminLoggedOn`), else FA, and then writes
//! `setup.tmp` into it with CreateFileW(GENERIC_WRITE, CREATE_ALWAYS).
//! The folder's creator may always do that: as its user (FA), or as an
//! enabled administrator (BA's FA) when its own entry gives only FRFX.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

use crate::win32::nt6::testing::{Sparse, guest_string};

const NAME: u32 = 0x0001_0000;
const SDDL: u32 = 0x0002_0000;
const OUT: u32 = 0x0003_0000;
const ATTRIBUTES: u32 = 0x0003_1000;
const SID_AT: u32 = 0x0003_2000;

struct Process {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
}

impl Process {
    fn new(x64: bool, token: Token) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.shared.borrow_mut().token = token;
        Self { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 }
    }

    /// `dll`'s `name` with `args`: its value and last error (cleared before).
    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
        use crate::kernel::syscall::{Args, SystemCalls};
        self.ctx.shared.borrow_mut().last_error = 0;
        let teb = self.m.current_tib();
        self.m.write_u32(teb + crate::win32::native::TEB_LAST_ERROR, 0).unwrap();
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{name}"));
        let value = if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) };
        (value, self.ctx.shared.borrow().last_error)
    }

    fn text(&mut self, at: u32, function: &str, text: &str) -> u64 {
        self.m.write_bytes(at, &guest_string(function, text)).unwrap();
        u64::from(at)
    }

    /// GetTempPathW's folder.
    fn temp_path(&mut self) -> String {
        let (length, _) = self.call("KERNEL32.dll", "GetTempPathW", &[260, u64::from(NAME)]);
        let bytes = self.m.read_bytes(NAME, 2 * length as usize).unwrap();
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16(&units).unwrap()
    }

    /// What IsAdminLoggedOn answers: CheckTokenMembership(0, BA).
    fn is_admin_logged_on(&mut self) -> bool {
        self.m.write_bytes(SID_AT, &Sid::parse("S-1-5-32-544").unwrap().to_bytes()).unwrap();
        let (ok, _) = self.call("ADVAPI32.dll", "CheckTokenMembership", &[0, u64::from(SID_AT), u64::from(OUT)]);
        assert_eq!(ok, 1);
        self.m.read_u32(OUT).unwrap() != 0
    }

    /// CreateSafeDirectory's folder at `folder`, then CreateFileW of
    /// `setup.tmp` in it: CreateDirectoryW's and CreateFileW's errors.
    fn inno(&mut self, folder: &str) -> (u32, u32) {
        let limit = self.is_admin_logged_on();
        let user = self.ctx.shared.borrow().token.user.sid.to_string();
        let rights = if limit { "FRFX" } else { "FA" };
        let sddl = format!("D:PAI(A;OICI;{rights};;;{user})(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)");
        let at = self.text(SDDL, "W", &sddl);
        let (ok, error) = self.call("ADVAPI32.dll", "ConvertStringSecurityDescriptorToSecurityDescriptorW", &[at, 1, u64::from(OUT), 0]);
        assert_eq!((ok, error), (1, 0), "{sddl}");
        let descriptor = self.m.read_ptr(OUT).unwrap();
        let ptr = if self.x64 { 8 } else { 4 };
        self.m.write_u32(ATTRIBUTES, 3 * ptr).unwrap();
        self.m.write_ptr(ATTRIBUTES + ptr, descriptor).unwrap();
        self.m.write_u32(ATTRIBUTES + 2 * ptr, 0).unwrap();
        let name = self.text(NAME, "W", folder);
        let (made, made_error) = self.call("KERNEL32.dll", "CreateDirectoryW", &[name, u64::from(ATTRIBUTES)]);
        assert_eq!(made == 1, made_error == 0, "{folder}");
        let file = self.text(NAME, "W", &format!("{folder}\\setup.tmp"));
        let (handle, error) = self.call("KERNEL32.dll", "CreateFileW", &[file, 0x4000_0000, 0, 0, 2, 0x80, 0]);
        let invalid = if self.x64 { u64::MAX } else { u64::from(u32::MAX) };
        if handle != invalid {
            assert_eq!(self.call("KERNEL32.dll", "CloseHandle", &[handle]).0, 1);
        }
        assert_eq!(handle == invalid, error != 0, "{folder}");
        (made_error, error)
    }
}

fn users() -> [(&'static str, Token, bool); 4] {
    let sid = |rid: u32| Sid::parse(&format!("S-1-5-21-7-8-9-{rid}")).unwrap();
    [
        ("elevated administrator", Token::user("Alice", sid(1000), true, "C:\\Users\\Alice", true), true),
        ("administrator, not elevated", Token::user("Alice", sid(1000), true, "C:\\Users\\Alice", false), false),
        ("standard user", Token::user("Bob", sid(1001), false, "C:\\Users\\Bob", false), false),
        // The runner's user on a drive C: with no accounts.
        ("built-in user", Token::legacy(), true),
    ]
}

#[test]
fn inno_setup_writes_into_the_temp_folder_it_made_with_its_own_dacl() {
    let drive = crate::win32::crt::TestDir::drive("inno1926");
    // (Spelled as the registry's folder, or there may be two, #2248.)
    std::fs::create_dir_all(drive.join("WINDOWS/Temp")).unwrap();
    for (n, (who, token, admin)) in users().into_iter().enumerate() {
        for x64 in [false, true] {
            // GetTempPath's folder; C:\Windows\Temp is SYSTEM's and an
            // elevated program's that sets TMP there.
            let temp = Process::new(x64, token.clone()).temp_path();
            assert!(temp.starts_with("C:\\"), "{who}: {temp}");
            std::fs::create_dir_all(drive.join(temp[3..].trim_end_matches('\\').replace('\\', "/"))).unwrap();
            let mut places = vec![("GetTempPath", temp.clone())];
            if admin {
                places.push(("Windows temp", "C:\\Windows\\Temp".to_string()));
            }
            for (place, base) in places {
                let mut p = Process::new(x64, token.clone());
                assert_eq!(p.is_admin_logged_on(), admin, "{who}");
                let folder = format!("{}\\is-{n}{}{}.tmp", base.trim_end_matches('\\'), u8::from(x64), place.len());
                assert_eq!(p.inno(&folder), (0, 0), "{who}, {place}, x64 {x64}");
                super::super::object_acl::forget_tree(&super::super::object_acl::file(&folder).unwrap());
            }
        }
    }
}
