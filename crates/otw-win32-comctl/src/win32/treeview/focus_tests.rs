//! A tree view as the three-way comparison of #2222 found Windows'
//! (`scripts/windows-oracle/tv2222.c`; Windows' lines kept from its x64
//! builds, version 5 without a manifest and version 6 with one; see
//! `notes/tv2222.md`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const V5: &str = include_str!("../testdata/tv2222-windows.txt");
const V6: &str = include_str!("../testdata/tv2222v6-windows.txt");

/// Windows' notifications ("notify tree CODE") after the first `step`
/// line of `section`, as far as the next step.
fn told_after<'a>(oracle: &'a str, section: &str, step: &str) -> Vec<&'a str> {
    oracle
        .lines()
        .skip_while(|line| *line != section)
        .skip_while(|line| *line != step)
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .filter_map(|line| line.strip_prefix("    notify tree "))
        .map(|line| line.split_whitespace().next().unwrap())
        .collect()
}

/// The probe's tree, nothing expanded: "first", "root" (children
/// "child1", with "grandchild", and "child2"), "other". Each item's
/// TVGN_NEXTVISIBLE and TVGN_PREVIOUSVISIBLE and the tree's
/// TVGN_LASTVISIBLE as Windows printed them in "lines:" (both versions;
/// `navigate`).
#[test]
fn a_trees_next_and_previous_visible_items_are_windows_for_hidden_items_too() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let lines: Vec<&str> = oracle.lines().skip_while(|l| *l != "lines:").collect();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        let mut program = Program::new(&ctx, 8);
        program.parented(false);
        let root = program.insert(TVI_ROOT, TVI_LAST, "root", 0);
        let other = program.insert(TVI_ROOT, TVI_LAST, "other", 0);
        let first = program.insert(TVI_ROOT, TVI_FIRST, "first", 0);
        let child1 = program.insert(root, TVI_LAST, "child1", 0);
        let child2 = program.insert(root, TVI_LAST, "child2", 0);
        let grandchild = program.insert(child1, TVI_LAST, "grandchild", 0);
        let names = [(0, "0"), (first, "first"), (root, "root"), (other, "other"), (child1, "child1"), (child2, "child2"), (grandchild, "grandchild")];
        let name = |h: u32| names.iter().find(|n| n.0 == h).map_or("?", |n| n.1);
        for (handle, label) in names.iter().skip(1) {
            let windows = lines.iter().find(|l| l.starts_with(&format!("    {label} parent "))).unwrap();
            let next = name(program.send(0x110A, 6, *handle));
            let previous = name(program.send(0x110A, 7, *handle));
            assert!(windows.ends_with(&format!(" next visible {next} previous visible {previous}")), "{windows} (OTW {next}, {previous}) v6 {v6}");
        }
        let windows = lines.iter().find(|l| l.starts_with("    root first ") && l.contains(" last visible ")).unwrap();
        assert!(windows.ends_with(&format!(" last visible {}", name(program.send(0x110A, 10, 0)))), "{windows}");
    }
}

/// "focus tree": NM_SETFOCUS alone; "destroy tree" (it had the focus):
/// NM_KILLFOCUS before its items' TVN_DELETEITEM; both versions.
#[test]
fn a_tree_tells_its_parent_of_the_focus_as_on_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        assert_eq!(told_after(oracle, "lines:", "  focus tree"), ["NM_SETFOCUS"]);
        assert_eq!(told_after(oracle, "lines:", "  destroy tree").first(), Some(&"NM_KILLFOCUS"));
        for ptr_size in [4, 8] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = ptr_size == 8;
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            let mut program = Program::new(&ctx, ptr_size);
            program.parented(false);
            program.send(user::WM_SETFOCUS, 0, 0);
            program.send(user::WM_KILLFOCUS, 0, 0);
            let codes: Vec<i32> = program.told.iter().map(|t| t.0).collect();
            assert_eq!(codes, [-7, -8], "{ptr_size} {v6}");
        }
    }
}
