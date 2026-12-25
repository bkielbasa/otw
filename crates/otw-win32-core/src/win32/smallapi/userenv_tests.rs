//! USERENV's profile folders and environment blocks, against Windows'
//! answers to `api1941.c` (testdata/api1941-windows.txt), as a 32-bit and
//! a 64-bit program call them. OTW's folders are its own; how the sizes
//! and errors go is Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, fill, get, lines, shown};
use crate::win32::{security::profile, GuestMemory};

const USERENV: &str = "USERENV.dll";
const BUF: u32 = 0x2000;
const SIZE: u32 = 0x1800;

fn error(ctx: &crate::win32::ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

#[test]
fn profile_folders_say_their_size_and_cut_a_short_buffer() {
    let windows = lines("Get").into_iter().filter(|l| l.contains("ProfileDirectoryW ") || l.contains("ProfilesDirectoryW ")).count();
    assert_eq!(windows, 9);
    for (ctx, mut m) in both() {
        let all_users = crate::win32::env::get(&ctx, "ALLUSERSPROFILE").unwrap_or_else(|| profile::PROGRAM_DATA.to_string());
        for (base, folder) in [
            ("GetProfilesDirectory", profile::USERS.to_string()),
            ("GetAllUsersProfileDirectory", all_users.clone()),
            ("GetDefaultUserProfileDirectory", format!("{}\\Default", profile::USERS)),
        ] {
            let length = folder.len() as u32;
            for wide in [true, false] {
                let name = format!("{base}{}", if wide { "W" } else { "A" });
                // No buffer.
                let _ = m.write_u32(SIZE, 0);
                ctx.shared.borrow_mut().last_error = 0xDEAD;
                assert_eq!(api(&ctx, &mut m, USERENV, &name, &[0, SIZE]), 0, "{name}");
                assert_eq!((error(&ctx), m.read_u32(SIZE).unwrap()), (122, length + 1), "{name}");
                // Three characters: two and a NUL.
                let _ = m.write_u32(SIZE, 3);
                fill(&mut m, BUF, 4, wide);
                assert_eq!(api(&ctx, &mut m, USERENV, &name, &[BUF, SIZE]), 0, "{name}");
                assert_eq!((error(&ctx), m.read_u32(SIZE).unwrap()), (122, length + 1), "{name}");
                assert_eq!(shown(&mut m, BUF, 4, wide), "C:\\u0000#", "{name}");
                // Room.
                let _ = m.write_u32(SIZE, 300);
                ctx.shared.borrow_mut().last_error = 0xDEAD;
                assert_eq!(api(&ctx, &mut m, USERENV, &name, &[BUF, SIZE]), 1, "{name}");
                assert_eq!((error(&ctx), m.read_u32(SIZE).unwrap()), (0xDEAD, length + 1), "{name}");
                assert_eq!(get(&mut m, BUF, wide), folder, "{name}");
            }
        }
        let _ = m.write_u32(SIZE, 77);
        assert_eq!(api(&ctx, &mut m, USERENV, "GetProfileType", &[SIZE]), 1);
        assert_eq!((error(&ctx), m.read_u32(SIZE).unwrap()), (0, 0), "a local profile");
    }
    assert_eq!(lines("GetProfilesDirectoryW 3 size=9 -> ret=0 err=122 out=\"C:\\u0000#\"").len(), 1);
    assert_eq!(lines("GetProfileType -> ret=1 err=0 type=0").len(), 1);
}

#[test]
fn an_environment_block_is_the_processes_variables() {
    for (ctx, mut m) in both() {
        crate::win32::env::set(&ctx, "OTW1941", Some("yes"));
        let _ = m.write_ptr(SIZE, 0);
        assert_eq!(api(&ctx, &mut m, USERENV, "CreateEnvironmentBlock", &[SIZE, 0, 1]), 1);
        let block = m.read_ptr(SIZE).unwrap() as u32;
        assert_ne!(block, 0);
        let mut strings = Vec::new();
        let mut at = block;
        loop {
            let text = get(&mut m, at, true);
            if text.is_empty() {
                break;
            }
            at += (text.encode_utf16().count() as u32 + 1) * 2;
            strings.push(text);
        }
        assert_eq!(strings, crate::win32::env::block(&ctx));
        assert!(strings.iter().any(|s| s == "OTW1941=yes"));
        assert_eq!(api(&ctx, &mut m, USERENV, "DestroyEnvironmentBlock", &[block]), 1);
        // Not inherited: what the user's programs start with.
        assert_eq!(api(&ctx, &mut m, USERENV, "CreateEnvironmentBlock", &[SIZE, 0, 0]), 1);
        let fresh = m.read_ptr(SIZE).unwrap() as u32;
        let first = get(&mut m, fresh, true);
        assert!(first.contains('='), "{first}");
        assert!(!crate::win32::env::for_user(&ctx.shared.borrow().token).iter().any(|(k, _)| k == "OTW1941"));
    }
}

/// RegisterGPNotification and UnregisterGPNotification, replayed against
/// Windows' answers to `gp2046.c` (testdata/gp2046-windows.txt, #2046):
/// VS Code stops its start when the machine's registration fails.
#[test]
fn group_policy_notifications_register_and_unregister_as_on_windows() {
    const WINDOWS: &str = include_str!("../testdata/gp2046-windows.txt");
    for (ctx, mut m) in both() {
        let mut out = Vec::new();
        let mut call = |m: &mut _, what: &str, name: &str, args: &[u32]| {
            ctx.shared.borrow_mut().last_error = 0;
            let ret = api(&ctx, m, USERENV, name, args);
            out.push(format!("{what}: ret {ret} err {}", error(&ctx)));
        };
        let event = |m: &mut _, manual: u32| api(&ctx, m, "KERNEL32.dll", "CreateEventW", &[0, manual, 0, 0]);
        let (machine, user, spare) = (event(&mut m, 0), event(&mut m, 1), event(&mut m, 0));
        let mutex = api(&ctx, &mut m, "KERNEL32.dll", "CreateMutexW", &[0, 0, 0]);
        let mut waits = Vec::new();
        call(&mut m, "register machine", "RegisterGPNotification", &[machine, 1]);
        waits.push(api(&ctx, &mut m, "KERNEL32.dll", "WaitForSingleObject", &[machine, 0]));
        call(&mut m, "register user", "RegisterGPNotification", &[user, 0]);
        waits.push(api(&ctx, &mut m, "KERNEL32.dll", "WaitForSingleObject", &[user, 0]));
        call(&mut m, "register machine again", "RegisterGPNotification", &[machine, 1]);
        call(&mut m, "register machine as user", "RegisterGPNotification", &[machine, 0]);
        call(&mut m, "register null", "RegisterGPNotification", &[0, 1]);
        call(&mut m, "register invalid", "RegisterGPNotification", &[0x1234_5678, 1]);
        call(&mut m, "register mutex", "RegisterGPNotification", &[mutex, 1]);
        call(&mut m, "unregister machine", "UnregisterGPNotification", &[machine]);
        call(&mut m, "unregister machine again", "UnregisterGPNotification", &[machine]);
        call(&mut m, "unregister user", "UnregisterGPNotification", &[user]);
        call(&mut m, "unregister spare (never registered)", "UnregisterGPNotification", &[spare]);
        call(&mut m, "unregister null", "UnregisterGPNotification", &[0]);
        call(&mut m, "unregister invalid", "UnregisterGPNotification", &[0x1234_5678]);
        call(&mut m, "unregister mutex", "UnregisterGPNotification", &[mutex]);
        call(&mut m, "register spare", "RegisterGPNotification", &[spare, 1]);
        api(&ctx, &mut m, "KERNEL32.dll", "CloseHandle", &[spare]);
        call(&mut m, "unregister spare closed", "UnregisterGPNotification", &[spare]);
        // (The waits' lines go after the registrations', as the probe
        // prints them.)
        out.insert(1, format!("register machine wait: {}", waits[0]));
        out.insert(3, format!("register user wait: {}", waits[1]));
        let windows: Vec<&str> = WINDOWS.lines().collect();
        assert_eq!(out, windows);
        // The machine's third registration is left: taken away for the
        // next round.
        assert_eq!(api(&ctx, &mut m, USERENV, "UnregisterGPNotification", &[machine]), 1);
        assert_eq!(api(&ctx, &mut m, USERENV, "UnregisterGPNotification", &[machine]), 0);
    }
}
