//! What OTW's files of the system DLLs export (`system_exports.txt`, read
//! from the sources by `scripts/api-inventory.py own-exports`) against
//! what OTW serves when it runs (#2476): every export of Windows' DLLs
//! (`scripts/api-inventory/exports`, x64 and x86) is asked of OTW as an
//! import and GetProcAddress ask, by its argument count, for a 32-bit and
//! for a 64-bit program, and both files of the DLL are held to the
//! answers. A function a program gets from the DLL and does not
//! find in the DLL's file, or the other way round, is a shape of source
//! the script cannot read: teach it that (`arms` and `classify` there),
//! or say in `scripts/api-inventory/own-exports-allowed.txt` why the two
//! differ. This crate has the test because only here every DLL family is
//! registered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::{ImportName, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_I386};
use crate::kernel::syscall::SystemCalls;
use crate::win32::{also_exported, api_set_host, msvcrt, system_exports, ApiContext};

const ALLOWED: &str = include_str!("../../scripts/api-inventory/own-exports-allowed.txt");

/// (Ordinal, name) of each export of Windows' `dll`, the 64-bit one or
/// (`pe32`) the 32-bit one, which has a list only where it is another.
fn exports_of_windows(dll: &str, pe32: bool) -> Vec<(u16, Option<String>)> {
    let path = |arch| format!("{}/scripts/api-inventory/exports/{arch}/{dll}.txt", env!("CARGO_MANIFEST_DIR"));
    let narrow = pe32.then(|| ::std::fs::read_to_string(path("x86")).ok()).flatten();
    let text = narrow.unwrap_or_else(|| ::std::fs::read_to_string(path("x64")).unwrap_or_else(|error| panic!("{dll}: {error}")));
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            Some((words.next()?.parse().ok()?, words.next().map(str::to_owned)))
        })
        .collect()
}

/// One allowed difference: `+` (listed, not served) or `-` (served, not
/// listed), the DLL, the name (`Prefix*`: every name that starts so).
struct Allowed {
    listed: bool,
    dll: &'static str,
    name: &'static str,
}

fn allowed() -> Vec<Allowed> {
    ALLOWED
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            assert!(words.len() > 3 && (words[0] == "+" || words[0] == "-"), "{line:?} is not `+|- DLL NAME REASON`");
            Allowed { listed: words[0] == "+", dll: words[1], name: words[2] }
        })
        .collect()
}

impl Allowed {
    fn covers(&self, listed: bool, dll: &str, name: &str) -> bool {
        let named = match self.name.strip_suffix('*') {
            Some(prefix) => name.starts_with(prefix),
            None => name == self.name,
        };
        self.listed == listed && self.dll == dll && named
    }
}

/// Whether a program gets `import` of `dll`: as an import of the DLL or by
/// GetProcAddress, which asks the DLL whose functions it has
/// (KERNELBASE's are KERNEL32's); a function OTW counts the arguments of,
/// or MSVCRT's data.
fn served(ctx: &ApiContext, dll: &str, import: &ImportName, x64: bool) -> bool {
    let data = msvcrt::is_msvcrt(dll) && import.as_str().is_some_and(|name| msvcrt::data_import(name).is_some());
    data || [dll, api_set_host(dll).unwrap_or(dll)].into_iter().any(|dll| {
        if x64 {
            ctx.arg_count64(dll, import).is_some()
        } else {
            ctx.arg_count(dll, import).is_some()
        }
    })
}

#[test]
fn the_files_of_the_system_dlls_export_what_otw_serves() {
    let ctx32 = ApiContext::default();
    let ctx64 = ApiContext::default();
    ctx64.shared.borrow_mut().x64 = true;
    let allowed = allowed();
    let mut used = vec![false; allowed.len()];
    let mut dump = String::new();
    let mut wrong = Vec::new();
    // Each DLL's 64-bit file, then its 32-bit one (#2421).
    for (dll, pe32) in system_exports::dlls().flat_map(|dll| [(dll, false), (dll, true)]) {
        let file = if pe32 { "32-bit" } else { "64-bit" };
        let machine = if pe32 { IMAGE_FILE_MACHINE_I386 } else { IMAGE_FILE_MACHINE_AMD64 };
        let mut unknown: std::collections::HashSet<(u16, Option<String>)> =
            system_exports::of_machine(dll, machine).iter().map(|export| (export.ordinal, export.name.map(str::to_owned))).collect();
        for export in exports_of_windows(dll, pe32) {
            let listed = unknown.remove(&export);
            let (ordinal, name) = export;
            let shown = name.clone().unwrap_or_else(|| format!("#{ordinal}"));
            let import = name.map_or(ImportName::Ordinal(ordinal), ImportName::ByName);
            let (in32, in64) = (served(&ctx32, dll, &import, false), served(&ctx64, dll, &import, true));
            // A function of another DLL (`also_exported`, #2486): the count
            // of the file's own width (`ALSO_ONE_WIDTH` in the script).
            // Else either program's: the script tells no widths apart.
            let another = import.as_str().is_some_and(|name| also_exported::owner(dll, name).is_some());
            let has = match (another, pe32) {
                (true, true) => in32,
                (true, false) => in64,
                (false, _) => in32 || in64,
            };
            if has == listed {
                continue;
            }
            dump += &format!("{} {dll} {shown} {file} x86:{in32} x64:{in64}\n", if listed { '+' } else { '-' });
            match allowed.iter().position(|a| a.covers(listed, dll, &shown)) {
                Some(index) => used[index] = true,
                None => wrong.push(format!("{} {dll} {shown} ({file})", if listed { '+' } else { '-' })),
            }
        }
        // An ordinal or a name the Windows DLL of that width has not.
        wrong.extend(unknown.iter().map(|(ordinal, name)| format!("+ {dll} {ordinal} {name:?} ({file}): not in Windows' list")));
    }
    if let Some(path) = std::env::var_os("OTW_SYSTEM_EXPORTS_OUT") {
        ::std::fs::write(path, dump).expect("the differences written");
    }
    assert!(
        wrong.is_empty(),
        "{} exports differ (+ the file has it and OTW does not serve it, - the other way round):\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    let stale: Vec<String> = allowed.iter().zip(used).filter(|(_, used)| !used).map(|(a, _)| format!("{} {}", a.dll, a.name)).collect();
    assert!(stale.is_empty(), "allowed differences that are none: {}", stale.join(", "));
}
