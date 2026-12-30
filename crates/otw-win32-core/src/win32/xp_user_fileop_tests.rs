//! SHFileOperation with wildcards and with a destination that is not there
//! (#3004): the lines Windows printed (`testdata/shfilewild3004-windows.txt`),
//! each done again on a drive of the test's own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/shfilewild3004-windows.txt");

const FROM: u64 = 0x8_0001_0000;
const TO: u64 = 0x8_0002_0000;
const OP: u64 = 0x8_0003_0000;

/// The names under `host` in order, as the probe lists them.
fn list(host: &::std::path::Path, under: &str, out: &mut String) {
    let mut entries: Vec<_> = ::std::fs::read_dir(host).unwrap().map(|entry| entry.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        let name = format!("{under}{}", path.file_name().unwrap().to_string_lossy());
        if path.is_dir() {
            out.push_str(&format!(" {name}\\"));
            list(&path, &format!("{name}\\"), out);
        } else {
            out.push_str(&format!(" {name}={}", ::std::fs::read_to_string(&path).unwrap()));
        }
    }
}

/// `names` (`|` between them) in the folder C:\w as a list of the call's.
fn put_list(m: &mut High, at: u64, names: &str) {
    let text: String = names.split('|').map(|name| format!("C:\\w\\{name}\0")).chain(["\0".to_string()]).collect();
    m.write_bytes_at(at, &text.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>()).unwrap();
}

#[test]
fn wildcards_do_what_they_do_on_windows() {
    let drive = crate::win32::crt::TestDir::drive("shfilewild3004");
    let root = drive.join("w");
    let (ctx, mut m) = (ApiContext::default(), High::new());
    ctx.shared.borrow_mut().x64 = true;
    let mut cases = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let _ = ::std::fs::remove_dir_all(&root);
        for folder in ["src/empty", "src/sub", "dst"] {
            ::std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for (name, text) in [("src/a.txt", "A"), ("src/b.dat", "B"), ("src/noext", "N"), ("src/sub/c.txt", "C"), ("dst/a.txt", "old")] {
            ::std::fs::write(root.join(name), text).unwrap();
        }
        let (asked, _) = line.split_once(": ").unwrap();
        let words: Vec<&str> = asked.split(' ').collect();
        let [what, from, ">", to, "flags", flags] = words[..] else { panic!("{line}") };
        let function = ["move", "copy", "delete", "rename"].iter().position(|name| *name == what).unwrap() as u32 + 1;
        put_list(&mut m, FROM, from);
        put_list(&mut m, TO, to);
        m.write_bytes_at(OP, &[0; 56]).unwrap();
        m.write_u32_at(OP + 8, function).unwrap();
        m.write_u64_at(OP + 16, FROM).unwrap();
        m.write_u64_at(OP + 24, if to == "-" { 0 } else { TO }).unwrap();
        m.write_u32_at(OP + 32, 0x614 | u32::from_str_radix(flags, 16).unwrap()).unwrap();
        m.write_u32_at(OP + 36, 7).unwrap();
        let name = ImportName::ByName("SHFileOperationW".into());
        let answer = SystemCalls::call(&ctx, &mut m, "SHELL32.dll", &name, &Args::new(vec![OP], true), 0).unwrap().value;
        let answer = if answer == 0 { "0".to_string() } else { format!("{answer:#x}") };
        let mut disk = String::new();
        list(&root, "", &mut disk);
        assert_eq!(format!("{asked}: {answer} aborted {};{disk}", m.read_u32_at(OP + 36).unwrap()), line);
        cases += 1;
    }
    assert_eq!(cases, 31);
}
