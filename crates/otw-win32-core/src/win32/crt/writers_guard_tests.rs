//! The host_path writers guard (#894, #1175): no code but the listed writers writes to a path `host_path` gave; and the tests of its scanner.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// The byte after the `}` that closes the first `{` of `text`. Braces
/// in comments, strings and character literals do not count.
fn block_end(text: &str) -> Option<usize> {
    let b = text.as_bytes();
    let ident = |c: u8| c == b'_' || c.is_ascii_alphanumeric();
    let (mut i, mut depth) = (0, 0usize);
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                let mut open = 1;
                i += 2;
                while i < b.len() && open > 0 {
                    if b[i..].starts_with(b"/*") {
                        open += 1;
                        i += 2;
                    } else if b[i..].starts_with(b"*/") {
                        open -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            // r"..", r#".."#, br"..": to the same count of `#`.
            b'r' if i == 0 || !ident(b[i - 1]) || (b[i - 1] == b'b' && (i < 2 || !ident(b[i - 2]))) => {
                let hashes = b[i + 1..].iter().take_while(|c| **c == b'#').count();
                if b.get(i + 1 + hashes) == Some(&b'"') {
                    let close = format!("\"{}", "#".repeat(hashes));
                    let from = i + 2 + hashes;
                    i = text[from..].find(&close).map_or(b.len(), |at| from + at + close.len());
                    continue;
                }
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            // A character ('{', '\'', '\u{7d}'), not a lifetime ('a).
            b'\'' => {
                if b.get(i + 1) == Some(&b'\\') {
                    i += 3;
                    while i < b.len() && b[i] != b'\'' {
                        i += 1;
                    }
                } else if let Some(c) = text[i + 1..].chars().next() {
                    if b.get(i + 1 + c.len_utf8()) == Some(&b'\'') {
                        i += 1 + c.len_utf8();
                    }
                }
            }
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// An attribute line that keeps its item out of every build but a
/// test's: `#[cfg(test)]`, `#[cfg(all(test, ..))]`. Not
/// `#[cfg(any(test, ..))]`, which other builds have too.
fn only_in_tests(line: &str) -> bool {
    let Some(inner) = line.trim().strip_prefix("#[cfg(").and_then(|rest| rest.strip_suffix(")]")) else { return false };
    let Some(all) = inner.strip_prefix("all(").and_then(|rest| rest.strip_suffix(')')) else { return inner == "test" };
    let mut depth = 0;
    let mut parts = all.split(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    });
    parts.any(|part| part.trim() == "test")
}

/// A test module that a source says is in a file of its own
/// (`#[cfg(test)] mod name;`), with the `#[path]` given, if any.
#[derive(Debug, PartialEq)]
struct TestFile {
    name: String,
    path: Option<String>,
}

/// The lines of a source that are not test modules, and the test
/// modules it declares in other files. A module written in place
/// (`#[cfg(test)] mod name { .. }`) is left out to its closing brace,
/// wherever in the file it is; what follows it is kept.
fn without_tests(text: &str) -> Result<(String, Vec<TestFile>), String> {
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for line in text.split('\n') {
        lines.push((at, line));
        at += line.len() + 1;
    }
    let (mut code, mut files) = (String::new(), Vec::new());
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].1;
        if only_in_tests(line) {
            // Past the item's other attributes and comments.
            let (mut j, mut path) = (i + 1, None);
            while let Some(more) = lines.get(j).map(|l| l.1.trim()).filter(|l| l.starts_with("#[") || l.starts_with("//")) {
                if let Some(given) = more.strip_prefix("#[path = \"").and_then(|rest| rest.strip_suffix("\"]")) {
                    path = Some(given.to_string());
                }
                j += 1;
            }
            let item = lines.get(j).map_or("", |l| l.1.trim());
            let item = item.trim_start_matches("pub(crate) ").trim_start_matches("pub(super) ").trim_start_matches("pub ");
            if let Some(rest) = item.strip_prefix("mod ") {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                let after = rest[name.len()..].trim_start();
                if after.starts_with(';') {
                    files.push(TestFile { name, path });
                    i = j + 1;
                    continue;
                }
                if after.starts_with('{') {
                    let start = lines[j].0;
                    let end = start + block_end(&text[start..]).ok_or_else(|| format!("the test module `{name}` is not closed"))?;
                    // The line after the one with the closing brace.
                    i = lines.partition_point(|(line, _)| *line < end);
                    continue;
                }
            }
        }
        code.push_str(line);
        code.push('\n');
        i += 1;
    }
    Ok((code, files))
}

/// Every Rust source under `folders` that is not a test's, each
/// without its test modules. Which files are tests' is what the
/// sources say (`#[cfg(test)] mod name;`: `name.rs` and all of
/// `name/`), not what the files are called; one declared and not
/// found stops the scan, so that nothing is left out by mistake.
fn non_test_sources(folders: &[&::std::path::Path]) -> Vec<(PathBuf, String)> {
    fn walk(folder: &::std::path::Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = ::std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if path.is_dir() {
                // Not sources: build output and the tests' data.
                if name != "target" && name != "testdata" {
                    walk(&path, out);
                }
            } else if name.ends_with(".rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for folder in folders {
        walk(folder, &mut files);
    }
    let (mut sources, mut tests): (Vec<(PathBuf, String)>, Vec<PathBuf>) = (Vec::new(), Vec::new());
    for path in files {
        let text = ::std::fs::read_to_string(&path).unwrap();
        let (code, declared) = without_tests(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let folder = path.parent().unwrap();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        for TestFile { name, path: given } in declared {
            let (file, inside) = match given {
                Some(given) => (folder.join(&given), folder.join(&given).with_extension("")),
                None => {
                    // Beside mod.rs, lib.rs and main.rs; else in the
                    // folder named after the file.
                    let home = if matches!(stem.as_str(), "mod" | "lib" | "main") { folder.to_path_buf() } else { folder.join(&stem) };
                    (home.join(format!("{name}.rs")), home.join(&name))
                }
            };
            assert!(file.is_file() || inside.join("mod.rs").is_file(), "{}: the file of its test module `{name}` was not found", path.display());
            tests.push(file);
            tests.push(inside);
        }
        sources.push((path, code));
    }
    sources.retain(|(path, _)| !tests.iter().any(|test| path.starts_with(test)));
    sources
}

/// The lines of `code` (the file `name`) that write a file in a
/// function that calls this module's `host_path` (not `host_path_in`,
/// `host_path_to_write`, nor another type's method of the name): the
/// file, the function, the line. A function is one of a module or an
/// impl; what is nested deeper counts with the one around it.
fn host_path_writers(name: &str, code: &str) -> Vec<(String, String, String)> {
    const WRITES: [&str; 11] =
        ["fs::write(", "File::create(", "OpenOptions::new(", "File::options(", "fs::copy(", "set_permissions(", "set_modified(", "set_times(", "set_len(", "create_new(", "hard_link("];
    fn calls_host_path(line: &str) -> bool {
        line.match_indices("host_path(").any(|(at, _)| !line[..at].ends_with(|c: char| c == '.' || c == '_' || c.is_ascii_alphanumeric()))
    }
    let mut found = Vec::new();
    let mut function: Option<(String, Vec<&str>)> = None;
    let mut close = |function: &mut Option<(String, Vec<&str>)>| {
        if let Some((function, lines)) = function.take() {
            if lines.iter().any(|line| calls_host_path(line)) {
                found.extend(lines.iter().filter(|line| WRITES.iter().any(|w| line.contains(w))).map(|line| (name.to_string(), function.clone(), line.trim().to_string())));
            }
        }
    };
    for line in code.lines() {
        let indent = line.len() - line.trim_start().len();
        let head = line.trim_start().trim_start_matches("pub(crate) ").trim_start_matches("pub(super) ").trim_start_matches("pub ");
        if indent <= 4 && head.starts_with("fn ") {
            close(&mut function);
            let named: String = head[3..].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            function = Some((named, Vec::new()));
        }
        if let Some((_, body)) = &mut function {
            body.push(line);
        }
    }
    close(&mut function);
    found
}

/// #933: `host_path` gives the drive's own folders, but a file there
/// may still be a link to the host's file on a drive that shows a
/// host folder; an open refuses to write it (`open_host_with`), code
/// that writes the path itself would not. The functions that call
/// `host_path` and write files are these, each with why it cannot
/// reach such a link. A new one fails here: resolve the path for a
/// write (`resolve`), ask `host_path_to_write`, or open with
/// `open_host_with`; then list it. All code that is not a test's is
/// read (#1175): every file under crates/ and src/ but the test
/// modules' own, each without the test modules written in it.
#[test]
fn a_host_path_is_written_only_by_the_writers_listed() {
    // (file, function, the line that writes): why it is safe.
    const KNOWN: [(&str, &str, &str); 7] = [
        // The font copied to the drive, and the original copied to a
        // virtual store: both targets are under drive C:.
        ("crates/otw-win32-core/src/win32/crt/paths.rs", "resolve_checked", "let _ = std::fs::copy(font, &host);"),
        ("crates/otw-win32-core/src/win32/crt/paths.rs", "resolve_checked", "let _ = std::fs::copy(original, &target);"),
        // KERNEL32's calls: an open handle (SetEndOfFile), and paths
        // resolved for a write (CopyFile after `replace_shown`,
        // GetTempFileName); `host_path` there only asks.
        ("crates/otw-win32-core/src/win32/kernel32.rs", "dispatch_call", "(Some(file), Some(position)) => file.set_len(position).map_err(|e| e.kind()),"),
        ("crates/otw-win32-core/src/win32/kernel32.rs", "dispatch_call", "let copied = std::fs::copy(&from, &to).is_ok();"),
        ("crates/otw-win32-core/src/win32/kernel32.rs", "dispatch_call", "let created = std::fs::File::create(&host).map(|_| ());"),
        // Fixed paths of drive C:.
        ("crates/otw-win32-core/src/win32/security/store.rs", "save", "std::fs::write(&path, accounts.serialize()).map_err(|e| e.to_string())?;"),
        ("crates/otw-win32-core/src/win32/netcfg/hosts.rs", "ensure_file", "let _ = std::fs::write(folder.join(\"hosts\"), DEFAULT);"),
    ];
    let root = ::std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let sources = non_test_sources(&[root.join("crates").as_path(), root.join("src").as_path()]);
    assert!(sources.len() > 100, "the sources are at {}", root.display());
    let mut found: Vec<(String, String, String)> = Vec::new();
    for (path, code) in &sources {
        let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        found.extend(host_path_writers(&name, code));
    }
    let known: Vec<(String, String, String)> = KNOWN.iter().map(|(file, function, line)| (file.to_string(), function.to_string(), line.to_string())).collect();
    let new: Vec<_> = found.iter().filter(|writer| !known.contains(writer)).collect();
    assert!(new.is_empty(), "code that calls crt::host_path and writes a file itself, not listed (see this test's comment):\n{new:#?}");
    let gone: Vec<_> = known.iter().filter(|writer| !found.contains(writer)).collect();
    assert!(gone.is_empty(), "listed writers that are no longer there (remove them from the list):\n{gone:#?}");
}

/// #1175: the guard above reads a file past a test module. One
/// declared near the top of a file (`#[cfg(test)] mod x_tests;`, as
/// the split files have them) hides nothing below it; one written in
/// place is left out to its closing brace and no further.
#[test]
fn the_writers_guard_reads_all_of_a_file_but_its_test_modules() {
    let write = "    std::fs::write(crate::win32::crt::host_path(b\"C:\\\\a\"), b\"x\").unwrap();";
    let function = |name: &str| format!("pub fn {name}() {{\n{write}\n}}\n");
    let found = |source: &str| -> Vec<String> {
        let (code, _) = without_tests(source).unwrap();
        host_path_writers("a.rs", &code).into_iter().map(|(_, function, _)| function).collect()
    };
    // Below a declaration, and one with more attributes.
    let declared = ["mod parts;", "#[cfg(test)]", "mod a_tests;", "#[cfg(all(test, unix))]", "#[path = \"other.rs\"]", "pub(crate) mod b_tests;", "", &function("below")].join("\n");
    assert_eq!(found(&declared), ["below"]);
    let (code, files) = without_tests(&declared).unwrap();
    assert_eq!(files, [TestFile { name: "a_tests".into(), path: None }, TestFile { name: "b_tests".into(), path: Some("other.rs".into()) }]);
    assert!(code.contains("mod parts;") && !code.contains("tests") && !code.contains("cfg("), "{code}");
    // In a module written in place: not found, with braces in its
    // strings, characters and comments; what is before and after is.
    let inline = [
        &function("before") as &str,
        "#[cfg(test)]",
        "mod tests {",
        "    const OPEN: (char, &str, &[u8]) = ('{', \"{{ \\\" {\", br#\"{ \" {\"#);",
        "    // { and /* {",
        "    /* { /* { */ { */",
        "    fn held<'a>(x: &'a str) -> &'a str { x }",
        "    #[test]",
        &function("inside"),
        "}",
        &function("after"),
        "    #[cfg(test)]",
        "    mod nested { fn one() { host_path(b\"\"); std::fs::write(\"\", \"\"); } }",
        &function("last"),
    ]
    .join("\n");
    assert_eq!(found(&inline), ["before", "after", "last"]);
    // Only a test's: `any(test, ..)` is in other builds too, and a
    // function that is only a test's is still read.
    let other = ["#[cfg(any(test, feature = \"testing\"))]", "pub mod testing {", &function("helper"), "}", "#[cfg(test)]", &function("alone")].join("\n");
    assert_eq!(found(&other), ["helper", "alone"]);
    assert!(only_in_tests("#[cfg(test)]") && only_in_tests("    #[cfg(all(test, feature = \"std\"))]") && only_in_tests("#[cfg(all(unix, test))]"));
    assert!(!only_in_tests("#[cfg(any(test, unix))]") && !only_in_tests("#[cfg(all(unix, any(x, test, y)))]") && !only_in_tests("#[cfg(not(test))]") && !only_in_tests("#[test]"));
    // A module that does not close is said, not skipped to the end.
    assert!(without_tests("#[cfg(test)]\nmod tests {\n    fn a() {}\n").is_err());
    assert_eq!(block_end("mod a { '}' \"}\" r\"}\" /* } */ {} } rest"), Some(33));
    assert_eq!(block_end("} {"), None);
}

/// #1175: every file in every folder is read, but the files the
/// sources declare as test modules (the file and the folder of the
/// name), whatever they are called.
#[test]
fn the_writers_guard_walks_folders_and_leaves_out_declared_test_files() {
    let dir = TestDir::new("writers-guard");
    let write = "    std::fs::write(host_path(b\"C:\\\\a\"), b\"x\").unwrap();";
    let function = |name: &str| format!("fn {name}() {{\n{write}\n}}\n");
    let files = [
        ("lib.rs", format!("mod user;\n#[cfg(test)]\nmod test_support;\n{}", function("root"))),
        ("test_support.rs", function("support")),
        ("user.rs", format!("#[cfg(test)]\nmod tests;\n#[cfg(test)]\nmod paint_tests;\nmod paint;\n{}", function("user"))),
        ("user/paint.rs", format!("#[cfg(test)]\n#[path = \"elsewhere.rs\"]\nmod named;\n{}", function("paint"))),
        ("user/elsewhere.rs", function("elsewhere")),
        ("user/paint_tests.rs", function("paint_tests")),
        ("user/tests/mod.rs", format!("mod deep;\n{}", function("tests"))),
        ("user/tests/deep.rs", function("deep")),
        // Not declared a test's: read, whatever its name.
        ("user/menu/more_tests.rs", function("undeclared")),
        ("user/menu/deep/mod.rs", format!("#[cfg(test)]\nmod beside;\n{}", function("deepest"))),
        ("user/menu/deep/beside.rs", function("beside")),
        ("user/testdata/sample.rs", function("data")),
        ("user/notes.txt", function("text")),
    ];
    for (name, text) in &files {
        let path = dir.join(name);
        ::std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        ::std::fs::write(path, text).unwrap();
    }
    let mut found: Vec<(String, String)> = Vec::new();
    for (path, code) in non_test_sources(&[&*dir]) {
        let name = path.strip_prefix(&*dir).unwrap().to_string_lossy().replace('\\', "/");
        found.extend(host_path_writers(&name, &code).into_iter().map(|(file, function, _)| (file, function)));
    }
    found.sort();
    let expected = [("lib.rs", "root"), ("user.rs", "user"), ("user/menu/deep/mod.rs", "deepest"), ("user/menu/more_tests.rs", "undeclared"), ("user/paint.rs", "paint")];
    assert_eq!(found, expected.map(|(file, function)| (file.to_string(), function.to_string())));
}
