//! The files of `testdata/sxs2653-windows.txt`'s cases (#2653), made up:
//! what the replays in `sxs_tests.rs` and in the VM's tests start from.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::{Path, PathBuf};

use crate::kernel::pe::testing::pe;
use crate::kernel::resources::testing::with_manifests;

/// The kept lines, each its fields.
pub fn lines() -> impl Iterator<Item = Vec<&'static str>> {
    include_str!("testdata/sxs2653-windows.txt").lines().filter(|line| !line.starts_with('#')).map(|line| line.split('\t').collect())
}

/// The cases: each a name, its files and its `run` lines.
pub fn cases() -> Vec<(&'static str, Vec<Vec<&'static str>>)> {
    let mut cases: Vec<(&str, Vec<Vec<&str>>)> = Vec::new();
    for line in lines() {
        match (line[0], cases.last_mut()) {
            ("case", _) => cases.push((line[1], Vec::new())),
            (_, Some(case)) => case.1.push(line),
            _ => {}
        }
    }
    assert_eq!(cases.len(), 40, "sxs2653-windows.txt's cases");
    cases
}

const ASSEMBLY: &str = "<assembly xmlns='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'>";

/// A manifest as it was, from the kept file's short words.
pub fn whole(text: &str, is64: bool) -> String {
    let words: Vec<&str> = text.trim_matches(['[', ']']).split(' ').collect();
    let text = match words.as_slice() {
        ["needs", needed @ ..] if text.starts_with('[') => {
            let needed: String = needed.iter().map(|name| needs(&format!("{{{name}}}"))).collect();
            format!("{{assembly}}{{app}}{needed}</assembly>")
        }
        [name, "has", files @ ..] if text.starts_with('[') => has(&format!("{{{name}}}"), files),
        _ => text.to_string(),
    };
    let identity = |name: &str| format!("type='win32' name='{name}' version='1.0.0.0' processorArchitecture='@'");
    let text = text.replace("{assembly}", ASSEMBLY).replace("{app}", &format!("<assemblyIdentity {}/>", identity("app")));
    let text = text.replace("{x}", &identity("asm.x")).replace("{y}", &identity("asm.y"));
    let (own, other) = if is64 { ("amd64", "x86") } else { ("x86", "amd64") };
    text.replace('@', own).replace('#', other)
}

/// A dependency on the assembly `identity`.
pub fn needs(identity: &str) -> String {
    format!("<dependency><dependentAssembly><assemblyIdentity {identity}/></dependentAssembly></dependency>")
}

/// The manifest of the assembly `identity` (`-`: that has none).
pub fn has(identity: &str, files: &[&str]) -> String {
    let identity = if identity == "-" { String::new() } else { format!("<assemblyIdentity {identity}/>") };
    let files: String = files.iter().map(|file| format!("<file name='{file}'/>")).collect();
    format!("{{assembly}}{identity}{files}</assembly>")
}

/// A made-up program or DLL: its imports, whether it has an entry point.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Leaf,
    Mid,
    /// Loads leaf.dll in its DllMain.
    Inner,
    Dyn,
    Imp,
    ImpMid,
}

struct Made {
    path: String,
    kind: Kind,
    manifests: Vec<(u32, String)>,
}

/// A case's folder.
pub struct Folder {
    root: PathBuf,
    is64: bool,
    made: Vec<Made>,
}

impl Folder {
    /// A new one at the host's `root`, with the three programs in `app`.
    pub fn new(root: &Path, is64: bool) -> Self {
        let mut folder = Self { root: root.to_path_buf(), is64, made: Vec::new() };
        for (path, kind) in [("app\\dyn.exe", Kind::Dyn), ("app\\imp.exe", Kind::Imp), ("app\\impmid.exe", Kind::ImpMid)] {
            folder.program(path, kind);
        }
        folder
    }

    pub fn host(&self, path: &str) -> PathBuf {
        self.root.join(path.replace('\\', "/"))
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let host = self.host(path);
        std::fs::create_dir_all(host.parent().unwrap()).unwrap();
        std::fs::write(host, bytes).unwrap();
    }

    fn program(&mut self, path: &str, kind: Kind) {
        self.made.push(Made { path: path.to_string(), kind, manifests: Vec::new() });
        self.make(self.made.len() - 1);
    }

    /// Writes a program or DLL, each linked at a base of its own.
    fn make(&self, index: usize) {
        let Made { path, kind, manifests } = &self.made[index];
        let leaf: (&str, &[&str]) = ("leaf.dll", &["leafwho"]);
        let (imports, exports): (Vec<(&str, &[&str])>, &[&str]) = match kind {
            Kind::Leaf => (Vec::new(), &["leafwho"]),
            Kind::Mid => (vec![leaf], &["who"]),
            Kind::Inner => (Vec::new(), &["who"]),
            Kind::Dyn => (Vec::new(), &[]),
            Kind::Imp => (vec![leaf], &[]),
            Kind::ImpMid => (vec![("mid.dll", &["who"])], &[]),
        };
        let dll = matches!(kind, Kind::Leaf | Kind::Mid | Kind::Inner);
        let mut file = pe(self.is64, dll, &imports, exports);
        if dll {
            // The optional header's ImageBase, and its entry point.
            let base = 0x1000_0000 + index as u32 * 0x10_0000;
            let at = 0x58 + if self.is64 { 24 } else { 28 };
            file[at..at + 4].copy_from_slice(&base.to_le_bytes());
            if *kind == Kind::Inner {
                file[0x58 + 16..0x58 + 20].copy_from_slice(&0x1000u32.to_le_bytes());
            }
        }
        if !manifests.is_empty() {
            file = with_manifests(file, manifests);
        }
        self.write(path, &file);
    }

    pub fn leaf(&mut self, path: &str) {
        self.program(path, Kind::Leaf);
    }

    pub fn text(&self, path: &str, text: &str) {
        self.write(path, whole(text, self.is64).as_bytes());
    }

    pub fn embed(&mut self, path: &str, number: u32, text: &str) {
        let index = self.made.iter().position(|made| made.path == path).expect("a file made before");
        self.made[index].manifests.push((number, whole(text, self.is64)));
        self.make(index);
    }

    /// Makes what a line of a case says; false for a `run` line.
    pub fn take(&mut self, line: &[&str]) -> bool {
        match line {
            ["leaf", path] => self.leaf(path),
            ["mid", path] => self.program(path, Kind::Mid),
            ["inner", path] => self.program(path, Kind::Inner),
            ["text", path, text] => self.text(path, text),
            ["embed", path, number, text] => self.embed(path, number.parse().unwrap(), text),
            ["asm", folder, name] => {
                self.leaf(&format!("{folder}\\asm.{name}\\leaf.dll"));
                self.text(&format!("{folder}\\asm.{name}\\asm.{name}.manifest"), &format!("[{name} has leaf.dll]"));
            }
            ["run", ..] => return false,
            other => panic!("{other:?}"),
        }
        true
    }
}
