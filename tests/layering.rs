//! The system is layered; each layer may use only the layers below it.
//!
//! The crates (#399, docs/crate-split.md): `otw-platform` at the bottom,
//! the kernel (`otw-kernel`) and the file systems (`otw-fs`) and the
//! shader code (`otw-shader`) on it, the Win32 core (`otw-win32-core`) on
//! those, the DLL families (`otw-win32-*`) on the core and on the few other
//! families section 5 allows, and `otw-vm` on top. `cargo metadata` gives
//! the dependencies; a reference that points up would not build, so the
//! check is that no `Cargo.toml` makes one possible.
//!
//! Inside `otw-vm` the layers are still modules, and this test reads
//! their sources for references upwards:
//!
//! 1. `win32`   — the Win32 subsystem (the crates', re-exported)
//! 2. `vm`      — a program: kernel process + Win32 system calls
//! 3. `session` — several programs on one desktop
//! 4. `shell`   — the desktop shell

use std::{fs, path::Path};

const LAYERS: &[&str] = &["win32", "vm", "session", "shell"];

fn sources(path: &Path, out: &mut Vec<(String, String)>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            sources(&entry.unwrap().path(), out);
        }
    } else if path.extension().is_some_and(|e| e == "rs") {
        out.push((
            path.display().to_string(),
            fs::read_to_string(path).unwrap(),
        ));
    }
}

/// The layers a source file refers to through `crate::` paths, including
/// grouped imports (`use crate::{a::b, c}`).
fn referenced_layers(text: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("crate::") {
        rest = &rest[at + "crate::".len()..];
        let heads: Vec<&str> = if let Some(group) = rest.strip_prefix('{') {
            // Top-level items of the group.
            let mut depth = 0;
            let mut items = vec![];
            let mut start = 0;
            for (index, ch) in group.char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' if depth == 0 => {
                        items.push(&group[start..index]);
                        break;
                    }
                    '}' => depth -= 1,
                    ',' if depth == 0 => {
                        items.push(&group[start..index]);
                        start = index + 1;
                    }
                    _ => {}
                }
            }
            items
        } else {
            vec![rest]
        };
        for head in heads {
            let name: String = head
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if let Some(layer) = LAYERS.iter().find(|layer| **layer == name) {
                found.push(*layer);
            }
        }
    }
    found
}

#[test]
fn layers_only_use_the_layers_below_them() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut violations = Vec::new();
    for (index, layer) in LAYERS.iter().enumerate() {
        let mut files = Vec::new();
        let dir = root.join(layer);
        if dir.is_dir() {
            sources(&dir, &mut files);
        } else {
            sources(&root.join(format!("{layer}.rs")), &mut files);
        }
        assert!(!files.is_empty(), "layer {layer} has sources");
        for (path, text) in files {
            for used in referenced_layers(&text) {
                let used_index = LAYERS.iter().position(|l| *l == used).unwrap();
                if used_index > index {
                    violations.push(format!("{path}: {layer} uses {used}"));
                }
            }
        }
    }
    violations.sort();
    violations.dedup();
    assert!(
        violations.is_empty(),
        "upward references:\n{}",
        violations.join("\n")
    );
}

/// The crates below the Win32 core, each with what it may use.
const BELOW_THE_CORE: &[(&str, &[&str])] = &[
    ("otw-platform", &[]),
    // The x86 interpreter for the aarch64 kernel (#1314): nothing of OTW.
    ("otw-x86emu", &[]),
    // The kernel shares the 32-bit x86 ABI (`abi32`) and the hosted
    // runner's interpreter mode over the interpreter (#1323).
    ("otw-kernel", &["otw-platform", "otw-x86emu"]),
    ("otw-fs", &["otw-platform", "otw-kernel"]),
    ("otw-shader", &["otw-platform"]),
    ("otw-win32-core", &["otw-platform", "otw-kernel", "otw-fs", "otw-shader"]),
];

/// The DLL families that may use another family, and which
/// (docs/crate-split.md, section 5). The others use only the core and
/// below.
const LEAF_USES: &[(&str, &[&str])] = &[
    ("otw-win32-gfx3d", &["otw-win32-d3dcompiler", "otw-win32-dwrite"]),
    ("otw-win32-gdiplus", &["otw-win32-dwrite"]),
    ("otw-win32-comctl", &["otw-win32-controls"]),
    ("otw-win32-dialogs", &["otw-win32-controls"]),
    ("otw-win32-shell", &["otw-win32-comctl", "otw-win32-com", "otw-win32-controls", "otw-win32-dialogs"]),
    ("otw-win32-net", &["otw-win32-controls"]),
    ("otw-win32-crypto", &["otw-win32-net"]),
    ("otw-win32-msi", &["otw-win32-controls", "otw-win32-crypto"]),
];

/// What a workspace crate may depend on; None for a crate this test does
/// not know (a new crate is placed here first).
fn allowed(package: &str, dependency: &str, workspace: &[String]) -> Option<bool> {
    if package == "otw-vm" {
        return Some(true);
    }
    if let Some((_, below)) = BELOW_THE_CORE.iter().find(|(name, _)| *name == package) {
        return Some(below.contains(&dependency));
    }
    if package.starts_with("otw-win32-") {
        let core_or_below = dependency == "otw-win32-core"
            || BELOW_THE_CORE.iter().any(|(name, _)| *name == dependency);
        let listed = LEAF_USES
            .iter()
            .any(|(leaf, uses)| *leaf == package && uses.contains(&dependency));
        return Some(core_or_below || listed || !workspace.iter().any(|w| w == dependency));
    }
    None
}

/// The workspace's packages and the names of their dependencies (but
/// dev-dependencies), from `cargo metadata --no-deps`.
fn workspace_dependencies() -> Vec<(String, Vec<String>)> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = std::process::Command::new(&cargo)
        .args(["metadata", "--format-version", "1", "--no-deps", "--offline"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap_or_else(|e| panic!("{cargo} metadata: {e}"));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let json = Json::parse(&String::from_utf8(output.stdout).unwrap());
    json.get("packages")
        .array()
        .iter()
        .map(|p| {
            // A dev-dependency is not built into the crate: a family's unit
            // tests may bring a family beside it (comctl's bring Uniscribe,
            // to see the kerning of a label, #866).
            let deps = p
                .get("dependencies")
                .array()
                .iter()
                .filter(|d| d.get("kind").string() != "dev")
                .map(|d| d.get("name").string().to_owned())
                .collect();
            (p.get("name").string().to_owned(), deps)
        })
        .collect()
}

#[test]
fn crates_use_only_the_crates_below_them() {
    let packages = workspace_dependencies();
    let workspace: Vec<String> = packages.iter().map(|(name, _)| name.clone()).collect();
    assert!(workspace.iter().any(|n| n == "otw-win32-core"), "{workspace:?}");
    let mut wrong = Vec::new();
    for (package, deps) in &packages {
        for dep in deps.iter().filter(|d| workspace.contains(d)) {
            match allowed(package, dep, &workspace) {
                Some(true) => {}
                Some(false) => wrong.push(format!("{package} uses {dep}")),
                None => wrong.push(format!("{package}: not placed in tests/layering.rs")),
            }
        }
    }
    wrong.sort();
    wrong.dedup();
    assert!(wrong.is_empty(), "crates that use crates above them:\n{}", wrong.join("\n"));
}

#[test]
fn every_dll_family_is_in_the_system() {
    // A family crate that `otw-vm` does not depend on is not in the
    // system: `leaves::register` cannot name it.
    let packages = workspace_dependencies();
    let top = &packages.iter().find(|(name, _)| name == "otw-vm").expect("otw-vm").1;
    let families: Vec<&String> =
        packages.iter().map(|(n, _)| n).filter(|n| n.starts_with("otw-win32-") && *n != "otw-win32-core").collect();
    assert!(!families.is_empty());
    for name in families {
        assert!(top.contains(name), "otw-vm does not depend on {name}");
    }
}

/// A workspace package as `cargo metadata --no-deps` gives it: its
/// features and what each turns on, and its dependencies.
struct Package {
    name: String,
    features: Vec<(String, Vec<String>)>,
    deps: Vec<Dep>,
}

struct Dep {
    name: String,
    /// Only this package's own tests are built with it.
    dev: bool,
    optional: bool,
    default_features: bool,
    features: Vec<String>,
}

fn packages(metadata: &Json) -> Vec<Package> {
    let strings = |j: &Json| j.array().iter().map(|s| s.string().to_owned()).collect::<Vec<_>>();
    metadata
        .get("packages")
        .array()
        .iter()
        .map(|p| Package {
            name: p.get("name").string().to_owned(),
            features: match p.get("features") {
                Json::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), strings(v))).collect(),
                _ => Vec::new(),
            },
            deps: p
                .get("dependencies")
                .array()
                .iter()
                .map(|d| Dep {
                    name: d.get("name").string().to_owned(),
                    dev: d.get("kind").string() == "dev",
                    optional: matches!(d.get("optional"), Json::Bool(true)),
                    default_features: matches!(d.get("uses_default_features"), Json::Bool(true)),
                    features: strings(d.get("features")),
                })
                .collect(),
        })
        .collect()
}

/// The features each workspace package is built with when `package`'s
/// tests are built alone (`cargo test -p package`): its own default
/// features, its dev-dependencies, and what those turn on in the packages
/// below. Cargo's rules for the workspace's own packages (the others'
/// features do not matter here).
fn features_alone(all: &[Package], package: &str) -> Vec<(String, Vec<String>)> {
    let mut on: Vec<(String, Vec<String>)> = vec![(package.to_owned(), vec!["default".to_owned()])];
    let mut optional_on: Vec<(String, String)> = Vec::new();
    loop {
        let mut add: Vec<(String, String)> = Vec::new();
        for (name, features) in &on {
            let Some(p) = all.iter().find(|p| &p.name == name) else { continue };
            // What a feature turns on: features of this package, optional
            // dependencies, features of a dependency.
            for feature in features {
                for item in p.features.iter().filter(|(f, _)| f == feature).flat_map(|(_, items)| items) {
                    if let Some(dep) = item.strip_prefix("dep:") {
                        optional_on.push((name.clone(), dep.to_owned()));
                    } else if let Some((dep, f)) = item.split_once('/') {
                        // `dep?/f` does not turn the dependency itself on.
                        if !dep.ends_with('?') {
                            optional_on.push((name.clone(), dep.to_owned()));
                        }
                        add.push((dep.trim_end_matches('?').to_owned(), f.to_owned()));
                    } else {
                        add.push((name.clone(), item.clone()));
                    }
                }
            }
            // What the dependencies it is built with ask for.
            for dep in &p.deps {
                let built = (!dep.dev || name == package)
                    && (!dep.optional || optional_on.iter().any(|(n, d)| n == name && d == &dep.name));
                if !built || !all.iter().any(|p| p.name == dep.name) {
                    continue;
                }
                add.push((dep.name.clone(), String::new()));
                if dep.default_features {
                    add.push((dep.name.clone(), "default".to_owned()));
                }
                add.extend(dep.features.iter().map(|f| (dep.name.clone(), f.clone())));
            }
        }
        let mut changed = false;
        for (name, feature) in add {
            let at = on.iter().position(|(n, _)| n == &name).unwrap_or_else(|| {
                on.push((name.clone(), Vec::new()));
                changed = true;
                on.len() - 1
            });
            if !feature.is_empty() && !on[at].1.contains(&feature) {
                on[at].1.push(feature);
                changed = true;
            }
        }
        if !changed {
            return on;
        }
    }
}

/// The packages built for bare metal (without their `std`) beside
/// packages built for the host, when `package`'s tests are built alone.
fn without_std_alone(all: &[Package], package: &str) -> Vec<String> {
    let on = features_alone(all, package);
    let has_std = |name: &str| all.iter().any(|p| p.name == name && p.features.iter().any(|(f, _)| f == "std"));
    let (with, without): (Vec<_>, Vec<_>) =
        on.iter().filter(|(name, _)| has_std(name)).partition(|(_, features)| features.iter().any(|f| f == "std"));
    if with.is_empty() {
        return Vec::new();
    }
    without.into_iter().map(|(name, _)| name.clone()).collect()
}

/// `cargo test -p otw-win32-comctl` alone did not compile (#900): its tests
/// use Uniscribe (`otw-win32-dwrite`), named without default features, so
/// Uniscribe was built without `std` while the core under it had `std` from
/// comctl's own. `cargo test --workspace` hid it: there some other crate
/// turns the feature on. No crate's own test build may mix the two.
#[test]
fn each_crates_tests_build_alone() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let output = std::process::Command::new(&cargo)
        .args(["metadata", "--format-version", "1", "--no-deps", "--offline"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap_or_else(|e| panic!("{cargo} metadata: {e}"));
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let all = packages(&Json::parse(&String::from_utf8(output.stdout).unwrap()));
    assert!(all.len() > 10, "the workspace's packages");
    // The rules see what is there: the core's tests build the kernel with
    // `std`, `emulator` and its test helpers.
    let core = features_alone(&all, "otw-win32-core");
    let kernel = &core.iter().find(|(n, _)| n == "otw-kernel").expect("the kernel under the core").1;
    for feature in ["std", "emulator", "testing"] {
        assert!(kernel.iter().any(|f| f == feature), "{feature}: {kernel:?}");
    }
    let mut wrong = Vec::new();
    for package in &all {
        for name in without_std_alone(&all, &package.name) {
            wrong.push(format!("`cargo test -p {}` builds {name} without its `std` feature", package.name));
        }
    }
    assert!(wrong.is_empty(), "name the feature in the [dev-dependencies] line:\n{}", wrong.join("\n"));
}

#[test]
fn a_crate_built_without_std_beside_one_with_it_is_found() {
    let json = |text: &str| packages(&Json::parse(text));
    let base = r#"{"name": "base", "features": {"default": ["std"], "std": []}, "dependencies": []}"#;
    let side = r#"{"name": "side", "features": {"default": ["std"], "std": ["base/std"]},
        "dependencies": [{"name": "base", "kind": null, "optional": false, "uses_default_features": false, "features": []}]}"#;
    let top = |dev: &str| {
        format!(
            r#"{{"packages": [{base}, {side}, {{"name": "top", "features": {{"default": ["std"], "std": ["base/std"]}},
            "dependencies": [{{"name": "base", "kind": null, "optional": false, "uses_default_features": false, "features": []}},
            {{"name": "side", "kind": "dev", "optional": false, "uses_default_features": false, "features": [{dev}]}}]}}]}}"#
        )
    };
    // As comctl had Uniscribe: for its tests only, without `std`.
    assert_eq!(without_std_alone(&json(&top("")), "top"), ["side"]);
    assert!(without_std_alone(&json(&top(r#""std""#)), "top").is_empty());
    // Built alone, `side` has no such trouble, and `top`'s dev-dependency
    // is not part of anything that merely uses `top`.
    assert!(without_std_alone(&json(&top("")), "side").is_empty());
    assert_eq!(features_alone(&json(&top("")), "base"), [("base".to_owned(), vec!["default".to_owned(), "std".to_owned()])]);
}

/// Just enough JSON for `cargo metadata`.
#[derive(Debug)]
enum Json {
    Null,
    Bool(bool),
    Number,
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn parse(text: &str) -> Json {
        Self::value(text.as_bytes(), &mut 0)
    }

    fn get(&self, key: &str) -> &Json {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v).unwrap_or(&Json::Null),
            _ => &Json::Null,
        }
    }

    fn array(&self) -> &[Json] {
        match self {
            Json::Array(items) => items,
            _ => &[],
        }
    }

    fn string(&self) -> &str {
        match self {
            Json::String(s) => s,
            _ => "",
        }
    }

    fn skip(b: &[u8], at: &mut usize) {
        while *at < b.len() && b[*at].is_ascii_whitespace() {
            *at += 1;
        }
    }

    fn value(b: &[u8], at: &mut usize) -> Json {
        Self::skip(b, at);
        match b[*at] {
            b'{' => {
                *at += 1;
                let mut fields = Vec::new();
                loop {
                    Self::skip(b, at);
                    if b[*at] == b'}' {
                        *at += 1;
                        return Json::Object(fields);
                    }
                    let Json::String(key) = Self::value(b, at) else { panic!("a key at {at}") };
                    Self::skip(b, at);
                    assert_eq!(b[*at], b':');
                    *at += 1;
                    fields.push((key, Self::value(b, at)));
                    Self::skip(b, at);
                    if b[*at] == b',' {
                        *at += 1;
                    }
                }
            }
            b'[' => {
                *at += 1;
                let mut items = Vec::new();
                loop {
                    Self::skip(b, at);
                    if b[*at] == b']' {
                        *at += 1;
                        return Json::Array(items);
                    }
                    items.push(Self::value(b, at));
                    Self::skip(b, at);
                    if b[*at] == b',' {
                        *at += 1;
                    }
                }
            }
            b'"' => {
                *at += 1;
                let mut s = Vec::new();
                while b[*at] != b'"' {
                    if b[*at] == b'\\' {
                        *at += 1;
                        match b[*at] {
                            b'n' => s.push(b'\n'),
                            b't' => s.push(b'\t'),
                            b'u' => {
                                // Not in the names this test reads.
                                s.push(b'?');
                                *at += 4;
                            }
                            c => s.push(c),
                        }
                    } else {
                        s.push(b[*at]);
                    }
                    *at += 1;
                }
                *at += 1;
                Json::String(String::from_utf8_lossy(&s).into_owned())
            }
            b't' | b'f' => {
                let value = b[*at] == b't';
                *at += if value { 4 } else { 5 };
                Json::Bool(value)
            }
            b'n' => {
                *at += 4;
                Json::Null
            }
            _ => {
                while *at < b.len() && matches!(b[*at], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    *at += 1;
                }
                Json::Number
            }
        }
    }
}

#[test]
fn the_json_reader_reads_what_cargo_writes() {
    let json = Json::parse(r#"{"packages": [{"name": "a\"b", "n": -1.5e3, "t": true, "x": null,
        "dependencies": [{"name": "c", "kind": null}]}], "v": 1}"#);
    let package = &json.get("packages").array()[0];
    assert_eq!(package.get("name").string(), "a\"b");
    assert_eq!(package.get("dependencies").array()[0].get("name").string(), "c");
    assert!(matches!(json.get("v"), Json::Number));
    assert!(matches!(package.get("t"), Json::Bool(true)));
}

#[test]
fn the_kernel_does_not_know_win32_api_names() {
    // The kernel reaches API functions only through the system call
    // interface, so no Win32 function or DLL names appear in it.
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/otw-kernel/src"),
        &mut files,
    );
    for (path, text) in files {
        for name in [
            "GetMessageA",
            "__CxxFrameHandler",
            "OTW_DYNAMIC",
            "ApiContext",
            "SharedState",
        ] {
            assert!(!text.contains(name), "{path} mentions {name}");
        }
    }
}

/// The core uses no leaf (#399, #403): every reference between the
/// crates docs/crate-split.md proposes points down (a leaf may use the
/// core, the core may reach a leaf only through the DLL registry).
/// `scripts/module-deps.py --check` resolves the paths, imports and globs
/// (no compiler, about a second); what it prints names each reference
/// that points the wrong way.
#[test]
fn the_core_uses_no_leaf() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let python = std::env::var("OTW_PYTHON").unwrap_or_else(|_| "python3".into());
    let output = std::process::Command::new(&python)
        .arg(root.join("scripts/module-deps.py"))
        .arg("--root")
        .arg(root)
        .arg("--check")
        .output()
        .unwrap_or_else(|e| panic!("{python} (set OTW_PYTHON to another): {e}"));
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Every Windows oracle probe has a notes file whose front matter parses
/// and whose kept_as paths exist (#1137): `scripts/windows-oracle/index.py
/// --self-test` and `--check`, no compiler, well under a second.
#[test]
fn every_windows_oracle_probe_has_its_notes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let python = std::env::var("OTW_PYTHON").unwrap_or_else(|_| "python3".into());
    for arg in ["--self-test", "--check"] {
        let output = std::process::Command::new(&python)
            .arg("-I")
            .arg(root.join("scripts/windows-oracle/index.py"))
            .arg(arg)
            .output()
            .unwrap_or_else(|e| panic!("{python} (set OTW_PYTHON to another): {e}"));
        assert!(
            output.status.success(),
            "index.py {arg}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// The lines of `text` that make a process id up (#1212): a state set to
/// run as a written-out number or constant (`shared.pid = 0x7A40`,
/// `ctx.shared.borrow_mut().pid = SERVER`), or a process ended or closed
/// by one (`k.end(0x1014, 0)`, `close_all(0x7360)`).
///
/// The unit tests run side by side in one host process and share the
/// kernel's tables, keyed by process: open files' locks and share modes,
/// handles, windows, scripted input. Ending a process, or closing a
/// handle of one, gives up what that process holds there. Each test
/// state is a process of its own, its id drawn as a process's is
/// (`tid::next_id`, multiples of 4 from 0x1004 up); an id written out is
/// another test's process once the count gets there, and a locks test
/// lost its lock halfway (#1210). A test that needs another process
/// draws its id (`tid::next_id()`, `kobj::with(|k| k.new_pid(..))`) or
/// takes a state's own (`ctx.shared.borrow().pid`).
///
/// Process 1 is not made up: it is the headless runner's first program,
/// the role of the tests that set it.
///
/// OTW's own code is held to the same in one more form: a process or
/// thread id worked out from a number (`let pid = 0x7000 + handle`),
/// which lands in the range ids are drawn from and so can be a live
/// process's or thread's (#1218).
fn made_up_pids(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        let assigned = ["shared.pid = ", "borrow_mut().pid = "].iter().any(|set| {
            code.match_indices(set).any(|(at, _)| {
                let value = code[at + set.len()..].trim_end();
                let first = value.chars().next().unwrap_or(' ');
                (first.is_ascii_digit() || first.is_ascii_uppercase()) && value != "1;"
            })
        });
        let ended = [".end(", "close_all("].iter().any(|call| {
            code.match_indices(call)
                .any(|(at, _)| code[at + call.len()..].starts_with("0x"))
        });
        let worked_out = code.match_indices("id = ").any(|(at, _)| {
            let name = code[..at + 2].rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or("");
            let value = code[at + "id = ".len()..].split(';').next().unwrap_or("");
            (name.ends_with("pid") || name.ends_with("tid") || name.ends_with("thread_id") || name.ends_with("process_id"))
                && value.starts_with(|c: char| c.is_ascii_digit())
                && value.contains(['+', '|', '^', '*', '<'])
        });
        if assigned || ended || worked_out {
            found.push((n + 1, line.trim().to_string()));
        }
    }
    found
}

#[test]
fn no_test_makes_a_process_id_up() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("crates"), &mut files);
    let mut found = Vec::new();
    for (path, text) in &files {
        for (line, code) in made_up_pids(text) {
            found.push(format!("{path}:{line}: {code}"));
        }
    }
    assert!(
        found.is_empty(),
        "process ids written out or worked out from a number: draw them (tid::next_id) or take a state's own (#1212, #1218):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_made_up_pid_check_finds_what_it_should() {
    let text = "\
        ctx.shared.borrow_mut().pid = 0x7A40;\n\
        shared.pid = 42;\n\
        server.shared.borrow_mut().pid = SERVER;\n\
        k.end(0x1014, 0);\n\
        crate::win32::kobj::with(|k| k.close_all(0x7360));\n\
        ctx.shared.borrow_mut().pid = 1;\n\
        ctx.shared.borrow_mut().pid = pid;\n\
        shared.pid = kobj::with(|k| k.new_pid(0, false));\n\
        k.end(child, 0);\n\
        let bytes = l.end(8);\n\
        // shared.pid = 0x1234; in a comment\n\
        status.pid = 0;\n\
        let pid = 0x7000 + ctx.shared.borrow_mut().alloc_handle();\n\
        let main_tid = 0x1000 | slot;\n\
        let pid = crate::win32::tid::next_id();\n\
        let handle = 0x7000 + shared.alloc_handle();\n\
        let stride = pid + 4;\n";
    let found: Vec<usize> = made_up_pids(text).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [1, 2, 3, 4, 5, 13, 14]);
}

/// The longest a Rust source file may be (#1177). A longer file is split
/// by feature (#1132–#1174); a generator of tables writes several files.
const LONGEST_FILE: usize = 3000;

/// The `.rs` files under `path` that are longer than `limit` lines, with
/// their lengths. Third-party code (`vendor`), build output (`target`) and
/// folders whose name starts with a dot are not read.
fn files_longer_than(path: &Path, limit: usize, out: &mut Vec<(String, usize)>) {
    if path.is_dir() {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name == "vendor" || name == "target" || name.starts_with('.') {
            return;
        }
        for entry in fs::read_dir(path).unwrap() {
            files_longer_than(&entry.unwrap().path(), limit, out);
        }
    } else if path.extension().is_some_and(|e| e == "rs") {
        let lines = fs::read(path).unwrap().iter().filter(|b| **b == b'\n').count();
        if lines > limit {
            out.push((path.display().to_string(), lines));
        }
    }
}

#[test]
fn no_rust_file_is_longer_than_the_limit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut long = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        files_longer_than(&entry.unwrap().path(), LONGEST_FILE, &mut long);
    }
    long.sort();
    assert!(
        long.is_empty(),
        "longer than {LONGEST_FILE} lines; split by feature (scripts/code-map.py FILE shows its units): {long:?}"
    );
}

#[test]
fn the_length_check_finds_a_long_file_and_skips_what_is_not_ours() {
    let dir = std::env::temp_dir().join(format!("otw-long-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for sub in ["src/deep", "vendor", "target", ".hidden"] {
        fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let four = "a\nb\nc\nd\n";
    fs::write(dir.join("src/deep/long.rs"), four).unwrap();
    fs::write(dir.join("src/short.rs"), "a\nb\nc\n").unwrap();
    fs::write(dir.join("src/long.txt"), four).unwrap();
    fs::write(dir.join("vendor/long.rs"), four).unwrap();
    fs::write(dir.join("target/long.rs"), four).unwrap();
    fs::write(dir.join(".hidden/long.rs"), four).unwrap();
    let mut long = Vec::new();
    for entry in fs::read_dir(&dir).unwrap() {
        files_longer_than(&entry.unwrap().path(), 3, &mut long);
    }
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(long.len(), 1, "{long:?}");
    assert!(long[0].0.ends_with("long.rs") && long[0].0.contains("deep"));
    assert_eq!(long[0].1, 4);
}
