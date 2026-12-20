//! scripts/code-map.py (#1136), the code map agents read instead of
//! grepping and paging through files: its own self-test (the parser's
//! fixtures), then a lookup in this workspace. No build. Skipped where
//! python3 is missing.

use std::path::Path;
use std::process::Command;

fn code_map(args: &[&str]) -> Option<String> {
    let ok = Command::new("python3").arg("--version").output().is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("skipping: python3 missing");
        return None;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = Command::new("python3")
        .arg("-I")
        .arg(root.join("scripts/code-map.py"))
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Some(String::from_utf8(out.stdout).unwrap())
}

#[test]
fn self_test() {
    code_map(&["--self-test"]);
}

/// Found with its doc comment and attribute: the range starts at the
/// `///` line and ends at the closing brace.
#[test]
fn the_map_finds_this_test() {
    let Some(out) = code_map(&["--find", "the_map_finds_this_test"]) else { return };
    let src = include_str!("code_map.rs");
    let lines: Vec<&str> = src.lines().collect();
    let doc = lines.iter().position(|l| l.starts_with("/// Found with")).unwrap() + 1;
    let end = doc + lines[doc..].iter().position(|l| *l == "}").unwrap() + 1;
    assert!(out.contains(&format!("tests/code_map.rs:{doc}-{end} fn")), "{out}");
}
