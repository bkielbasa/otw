//! #2977: `TVM_EXPAND` with `TVE_COLLAPSERESET` (`0x8000`) against what
//! Windows printed (`scripts/windows-oracle/tve2977.c`, run 53277528591,
//! kept as `testdata/tve2977-windows.txt` and `tve2977v6-windows.txt`,
//! comctl32 versions 5 and 6, x86 and x64), plus Dev-C++'s project-tree
//! refill sequence (`TTreeNode.DeleteChildren`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const V5: &str = include_str!("../testdata/tve2977-windows.txt");
const V6: &str = include_str!("../testdata/tve2977v6-windows.txt");

const TVE_COLLAPSE: u32 = 0x0001;
const TVE_EXPAND: u32 = 0x0002;
const TVE_COLLAPSERESET: u32 = 0x8000;

/// The blocks of a section (`states:`, `flags:`, `nested:`, `selection:`).
fn blocks<'a>(data: &'a str, section: &str) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut all: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut lines = data.lines().skip_while(|l| *l != section);
    let _ = lines.next();
    for line in lines {
        if !line.starts_with(' ') {
            break;
        }
        let trimmed = line.strip_prefix("  ").unwrap_or(line);
        if !trimmed.starts_with(' ') && line.ends_with(':') {
            all.push((trimmed.trim_end_matches(':'), Vec::new()));
        } else {
            all.last_mut().expect("block").1.push(line);
        }
    }
    all
}

struct Harness<'a> {
    program: Program<'a>,
    meta: Vec<(u32, String, u64)>,
    out: Vec<String>,
    cb_children: Option<i32>,
}

impl<'a> Harness<'a> {
    fn new(ctx: &'a ApiContext, ptr_size: u32, v6: bool) -> Self {
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut program = Program::new(ctx, ptr_size);
        program.parented(false);
        {
            let mut shared = ctx.shared.borrow_mut();
            let w = shared.gui.window_mut(program.hwnd).unwrap();
            w.style = 0x5000_0000 | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT;
            w.ex_style = 0x200; // WS_EX_CLIENTEDGE -> 220x200 outer, 216x196 client
            w.width = 220;
            w.height = 200;
            w.visible = true;
            shared.gui.window_mut(PARENT).unwrap().visible = true;
        }
        program.send(0x0001, 0, 0);
        let mut h = Self { program, meta: Vec::new(), out: Vec::new(), cb_children: None };
        h.drain();
        h
    }

    fn name_of(&self, handle: u32) -> String {
        if handle == 0 {
            return "0".into();
        }
        if handle == TVI_ROOT {
            return "TVI_ROOT".into();
        }
        self.meta.iter().find(|m| m.0 == handle).map_or_else(|| "h?".into(), |m| m.1.clone())
    }

    fn drain(&mut self) {
        for (_, handle, mask) in core::mem::take(&mut self.program.asked) {
            let name = self.name_of(handle);
            match self.cb_children {
                Some(c) => self.out.push(format!("    notify tree TVN_GETDISPINFOA item {name} mask {mask:x} -> children {c}")),
                None => self.out.push(format!("    notify tree TVN_GETDISPINFOA item {name} mask {mask:x}")),
            }
        }
        let log = core::mem::take(&mut self.program.log);
        let fields = core::mem::take(&mut self.program.fields);
        self.program.told.clear();
        let mut fields_iter = fields.into_iter();
        for line in log {
            if line.contains("WM_NOTIFYFORMAT") {
                self.out.push(line);
                continue;
            }
            let Some((code, action, old, new, old_param, new_param)) = fields_iter.next() else {
                continue;
            };
            match code {
                -401 | -402 | -405 | -406 => {
                    let what = match code {
                        -401 => "TVN_SELCHANGINGA",
                        -402 => "TVN_SELCHANGEDA",
                        -405 => "TVN_ITEMEXPANDINGA",
                        _ => "TVN_ITEMEXPANDEDA",
                    };
                    let (old_n, new_n) = (self.name_of(old[0]), self.name_of(new[0]));
                    self.out.push(format!(
                        "    notify tree {what} action {action:x} old {old_n} mask {:x} state {:x} new {new_n} mask {:x} state {:x} lparam {new_param}",
                        old[1], old[2], new[1], new[2]
                    ));
                }
                -409 | -458 => {
                    let what = if code == -458 { "TVN_DELETEITEMW" } else { "TVN_DELETEITEMA" };
                    let old_n = self.name_of(old[0]);
                    self.out.push(format!("    notify tree {what} old {old_n} mask {:x} lparam {old_param}", old[1]));
                }
                -417 | -419 => {
                    let words: Vec<&str> = line.split(' ').collect();
                    let idx = words[3].parse::<i32>().unwrap();
                    let handle = usize::try_from(idx).ok().and_then(|i| self.program.order.get(i).copied()).unwrap_or(0);
                    let item_n = self.name_of(handle);
                    let lparam = self.meta.iter().find(|m| m.0 == handle).map_or(0, |m| m.2);
                    let what = if code == -417 { "TVN_ITEMCHANGINGW" } else { "TVN_ITEMCHANGEDW" };
                    self.out.push(format!(
                        "    notify tree {what} changed {} item {item_n} new {} old {} lparam {lparam}",
                        words[5], words[7], words[9]
                    ));
                }
                _ => {}
            }
            if self.program.refuse.contains(&code) {
                self.out.push("    (refused)".into());
            }
        }
    }

    fn add_ex(&mut self, name: &str, parent: u32, text: &str, children: Option<i32>, state: u32, lparam: u64) -> u32 {
        let next = with_tree(self.program.ctx, self.program.hwnd, |t| t.next);
        if children == Some(I_CALLBACK) {
            self.program.answers.insert(next, ("", 0, self.cb_children.unwrap_or(0), false));
        }
        let (block, label) = (0x1_0000, 0x2_0000);
        self.program.write_bytes(block, &[0; 0x80]);
        self.program.write_bytes(label, &[text.as_bytes(), b"\0"].concat());
        let size = self.program.ptr_size;
        self.program.write_ptr(block, u64::from(parent));
        self.program.write_ptr(block + size, u64::from(TVI_LAST));
        let item = View::new(&mut self.program, &TVITEM, block + 2 * size);
        let mut mask = TVIF_TEXT | TVIF_PARAM;
        if let Some(c) = children {
            mask |= TVIF_CHILDREN;
            item.set(&mut self.program, 8, c as u32);
        }
        if state != 0 {
            mask |= TVIF_STATE;
            item.set(&mut self.program, 2, state);
            item.set(&mut self.program, 3, state);
        }
        item.set(&mut self.program, 0, mask);
        item.set(&mut self.program, 4, label);
        item.set_wide(&mut self.program, 9, lparam);
        let h = self.program.send(0x1100, 0, block);
        self.meta.push((h, name.into(), lparam));
        self.program.order.push(h);
        self.drain();
        h
    }

    fn add(&mut self, name: &str, parent: u32, text: &str, lparam: u64) -> u32 {
        self.add_ex(name, parent, text, None, 0, lparam)
    }

    fn set_state(&mut self, h: u32, mask: u32, state: u32) {
        let block = 0x1_4000;
        self.program.write_bytes(block, &[0; 0x60]);
        let item = View::new(&mut self.program, &TVITEM, block);
        item.set(&mut self.program, 0, 0x10 | TVIF_STATE);
        item.set(&mut self.program, 1, h);
        item.set(&mut self.program, 2, state);
        item.set(&mut self.program, 3, mask);
        self.program.send(0x110D, 0, block);
        self.drain();
    }

    fn send(&mut self, msg: u32, wparam: u32, lparam: u32) -> u32 {
        let r = self.program.send(msg, wparam, lparam);
        self.drain();
        r
    }

    fn sendp_expand(&mut self, wparam: u32, item: u32) -> u32 {
        let r = self.program.send(0x1102, wparam, item);
        self.drain();
        self.out.push(format!(
            "  tree TVM_EXPAND {wparam} {} -> {r} le=0",
            if item == 0 { "0" } else { "ptr" }
        ));
        r
    }

    fn status(&mut self, tag: &str, h: u32) {
        let block = 0x1_5000;
        self.program.write_bytes(block, &[0; 0x60]);
        let item = View::new(&mut self.program, &TVITEM, block);
        item.set(&mut self.program, 0, 0x10 | TVIF_STATE | TVIF_CHILDREN);
        item.set(&mut self.program, 1, h);
        item.set(&mut self.program, 3, 0xFFFF);
        self.program.send(0x110C, 0, block);
        self.drain();
        let item = View::new(&mut self.program, &TVITEM, block);
        let state = item.get32(&mut self.program, 2);
        let children = item.get32(&mut self.program, 8) as i32;
        let child = self.program.send(0x110A, 4, h);
        let sel = self.program.send(0x110A, 9, 0);
        let drop = self.program.send(0x110A, 8, 0);
        let count = self.program.send(0x1105, 0, 0);
        let mut line = format!(
            "    {tag}: state {state:x} children {children} child {} count {count} selection {}",
            self.name_of(child),
            self.name_of(sel)
        );
        if drop != 0 {
            line.push_str(&format!(" drop {}", self.name_of(drop)));
        }
        self.out.push(line);
    }

    fn children_line(&mut self, tag: &str, parent: u32) {
        let mut h = self.program.send(0x110A, 4, parent);
        let mut line = format!("    {tag}:");
        if h == 0 {
            line.push_str(" (none)");
        }
        while h != 0 {
            line.push_str(&format!(" {}", self.name_of(h)));
            h = self.program.send(0x110A, 1, h);
        }
        self.out.push(line);
    }

    fn destroy(&mut self) {
        self.send(user::WM_DESTROY, 0, 0);
    }
}

/// Dev-C++ 6.3 (#2977) empties the Project item before refilling it by
/// sending `TVM_EXPAND` with `TVE_COLLAPSE | TVE_COLLAPSERESET` (`0x8001`),
/// both when the project item is already expanded and when it is still
/// collapsed. Refilling must leave one copy of `a.cpp` and `b.cpp`, not
/// two, and clear `TVIS_EXPANDEDONCE` so expanding notifies again.
#[test]
fn dev_cpp_refill_keeps_a_single_copy_of_the_children() {
    for ptr_size in [4, 8] {
        for v6 in [false, true] {
            for expand_first in [true, false] {
                let ctx = ApiContext::default();
                let mut h = Harness::new(&ctx, ptr_size, v6);
                let project = h.add("project", TVI_ROOT, "Project1", 1);
                h.add("a1", project, "a.cpp", 2);
                h.add("b1", project, "b.cpp", 3);
                if expand_first {
                    assert_eq!(h.send(0x1102, TVE_EXPAND, project), 1);
                }
                let expected_ret = u32::from(expand_first);
                assert_eq!(h.send(0x1102, TVE_COLLAPSE | TVE_COLLAPSERESET, project), expected_ret);
                assert_eq!(h.program.names(project), Vec::<String>::new(), "ptr={ptr_size} v6={v6} expand_first={expand_first}");
                assert_eq!(h.program.send(0x1127, project, 0xFFFF), 0);
                h.add("a2", project, "a.cpp", 4);
                h.add("b2", project, "b.cpp", 5);
                assert_eq!(h.program.names(project), ["a.cpp", "b.cpp"], "ptr={ptr_size} v6={v6} expand_first={expand_first}");
                h.out.clear();
                assert_eq!(h.send(0x1102, TVE_EXPAND, project), 1);
                assert_eq!(h.out.len(), 2, "TVN_ITEMEXPANDING and TVN_ITEMEXPANDED fire again");
            }
        }
    }
}

/// All nine `states:` blocks of `tve2977.c` against Windows, in comctl32
/// versions 5 and 6 and in 32-bit and 64-bit guest layouts.
#[test]
fn tve_collapsereset_states_and_callbacks_match_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let all = blocks(oracle, "states:");
        assert_eq!(all.len(), 10);
        for ptr_size in [4, 8] {
            for &(name, ref win) in &all {
                let ctx = ApiContext::default();
                let mut h = Harness::new(&ctx, ptr_size, v6);
                match name {
                    "expanded 0x60 and refill" => {
                        let root = h.add("root", TVI_ROOT, "Project", 100);
                        h.add("kid1", root, "a.cpp", 101);
                        h.add("kid2", root, "b.cpp", 102);
                        h.add("other", TVI_ROOT, "Other", 103);
                        h.sendp_expand(TVE_EXPAND, root);
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after reset", root);
                        h.children_line("root children", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after second reset", root);
                        h.add("kid3", root, "a.cpp", 104);
                        h.add("kid4", root, "b.cpp", 105);
                        h.status("after refill", root);
                        h.children_line("refilled children", root);
                        h.sendp_expand(TVE_EXPAND, root);
                        h.status("after re-expand", root);
                        h.destroy();
                    }
                    "inserted expanded 0x20" => {
                        let root = h.add_ex("root", TVI_ROOT, "Root", None, TVIS_EXPANDED, 100);
                        h.add("kid1", root, "Kid 1", 101);
                        h.add("kid2", root, "Kid 2", 102);
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after reset", root);
                        h.destroy();
                    }
                    "collapsed after expand 0x40" => {
                        let root = h.add("root", TVI_ROOT, "Root", 100);
                        h.add("kid1", root, "Kid 1", 101);
                        h.add("kid2", root, "Kid 2", 102);
                        h.send(0x1102, TVE_EXPAND, root);
                        h.send(0x1102, TVE_COLLAPSE, root);
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after reset", root);
                        h.add("kid3", root, "Kid 3", 103);
                        h.sendp_expand(TVE_EXPAND, root);
                        h.status("after re-expand", root);
                        h.destroy();
                    }
                    "collapsed never expanded 0x0 with children" => {
                        let root = h.add("root", TVI_ROOT, "Project", 100);
                        h.add("kid1", root, "a.cpp", 101);
                        h.add("kid2", root, "b.cpp", 102);
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after reset", root);
                        h.children_line("root children", root);
                        h.destroy();
                    }
                    "collapsed 0x40 without children" => {
                        let root = h.add("root", TVI_ROOT, "Root", 100);
                        let kid1 = h.add("kid1", root, "Kid 1", 101);
                        h.send(0x1102, TVE_EXPAND, root);
                        h.send(0x1102, TVE_COLLAPSE, root);
                        h.send(0x1101, 0, kid1);
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after reset", root);
                        h.destroy();
                    }
                    "leaf cChildren 0 states 0, 0x20, 0x60" => {
                        let leaf0 = h.add("leaf0", TVI_ROOT, "Leaf 0", 100);
                        let leaf20 = h.add_ex("leaf20", TVI_ROOT, "Leaf 20", None, TVIS_EXPANDED, 101);
                        let leaf60 = h.add_ex("leaf60", TVI_ROOT, "Leaf 60", None, TVIS_EXPANDED | TVIS_EXPANDEDONCE, 102);
                        h.status("leaf0 before", leaf0);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, leaf0);
                        h.status("leaf0 after", leaf0);
                        h.status("leaf20 before", leaf20);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, leaf20);
                        h.status("leaf20 after", leaf20);
                        h.status("leaf60 before", leaf60);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, leaf60);
                        h.status("leaf60 after", leaf60);
                        h.destroy();
                    }
                    "explicit cChildren 1 without children" => {
                        let c0 = h.add_ex("c0", TVI_ROOT, "C0", Some(1), 0, 100);
                        let c20 = h.add_ex("c20", TVI_ROOT, "C20", Some(1), TVIS_EXPANDED, 101);
                        let c60 = h.add_ex("c60", TVI_ROOT, "C60", Some(1), TVIS_EXPANDED | TVIS_EXPANDEDONCE, 102);
                        h.status("c0 before", c0);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, c0);
                        h.status("c0 after", c0);
                        h.status("c20 before", c20);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, c20);
                        h.status("c20 after", c20);
                        h.status("c60 before", c60);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, c60);
                        h.status("c60 after", c60);
                        h.destroy();
                    }
                    "explicit cChildren 1 with children" => {
                        let root = h.add_ex("root", TVI_ROOT, "Root", Some(1), 0, 100);
                        h.add("kid1", root, "Kid 1", 101);
                        h.send(0x1102, TVE_EXPAND, root);
                        h.status("before reset", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after reset", root);
                        let delroot = h.add_ex("delroot", TVI_ROOT, "DelRoot", Some(1), 0, 102);
                        let delkid = h.add("delkid", delroot, "DelKid", 103);
                        h.send(0x1101, 0, delkid);
                        h.status("after TVM_DELETEITEM of last child", delroot);
                        h.destroy();
                    }
                    "callback cChildren" => {
                        h.cb_children = Some(0);
                        let cb0 = h.add_ex("cb0", TVI_ROOT, "CB0", Some(I_CALLBACK), 0, 100);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, cb0);
                        h.status("cb0 after", cb0);
                        h.cb_children = Some(1);
                        let cb1_empty = h.add_ex("cb1_empty", TVI_ROOT, "CB1E", Some(I_CALLBACK), 0, 101);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, cb1_empty);
                        h.status("cb1_empty after", cb1_empty);
                        let cb1_full = h.add_ex("cb1_full", TVI_ROOT, "CB1F", Some(I_CALLBACK), 0, 102);
                        h.add("cbkid", cb1_full, "CBKid", 103);
                        h.sendp_expand(TVE_EXPAND, cb1_full);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, cb1_full);
                        h.status("cb1_full after", cb1_full);
                        h.cb_children = None;
                        h.destroy();
                        let win_kept: Vec<&str> = win
                            .iter()
                            .copied()
                            .filter(|&l| {
                                l != "    notify tree TVN_GETDISPINFOA item cb0 mask 40"
                                    && l != "    notify tree TVN_GETDISPINFOA item cb1_empty mask 40"
                            })
                            .collect();
                        assert_eq!(h.out, win_kept, "v6={v6} ptr={ptr_size} {name}");
                        continue;
                    }
                    "invalid handles" => {
                        h.add("root", TVI_ROOT, "Root", 100);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, 0);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, TVI_ROOT);
                        h.destroy();
                    }
                    _ => panic!("unexpected block: {name}"),
                }
                assert_eq!(h.out, *win, "v6={v6} ptr={ptr_size} {name}");
            }
        }
    }
}

/// All twenty `flags:` blocks of `tve2977.c` (`0x8000`..`0x8004` across
/// `collapsed 0`, `expanded 0x60`, `expanded 0x20` and `collapsed 0x40`).
#[test]
fn tve_collapsereset_action_flags_match_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let all = blocks(oracle, "flags:");
        assert_eq!(all.len(), 20);
        for ptr_size in [4, 8] {
            for &(name, ref win) in &all {
                let rest = name.strip_prefix("flag 0x").unwrap();
                let (hex, mode) = rest.split_once(" on ").unwrap();
                let flag = u32::from_str_radix(hex, 16).unwrap();
                let ctx = ApiContext::default();
                let mut h = Harness::new(&ctx, ptr_size, v6);
                let init_state = if mode == "expanded 0x20" { TVIS_EXPANDED } else { 0 };
                let root = h.add_ex("root", TVI_ROOT, "Root", None, init_state, 100);
                h.add("kid1", root, "Kid 1", 101);
                h.add("kid2", root, "Kid 2", 102);
                if mode == "expanded 0x60" || mode == "collapsed 0x40" {
                    h.send(0x1102, TVE_EXPAND, root);
                }
                if mode == "collapsed 0x40" {
                    h.send(0x1102, TVE_COLLAPSE, root);
                }
                h.status("before", root);
                h.sendp_expand(flag, root);
                h.status("after", root);
                h.destroy();
                assert_eq!(h.out, *win, "v6={v6} ptr={ptr_size} {name}");
            }
        }
    }
}

/// All five `nested:` blocks of `tve2977.c` (multi-level deletion order and
/// `TVN_ITEMEXPANDINGA` refusal), plus user-initiated collapse refusal.
#[test]
fn tve_collapsereset_nested_children_and_refused_expanding_match_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let all = blocks(oracle, "nested:");
        assert_eq!(all.len(), 5);
        for ptr_size in [4, 8] {
            for &(name, ref win) in &all {
                let ctx = ApiContext::default();
                let mut h = Harness::new(&ctx, ptr_size, v6);
                match name {
                    "nested all expanded" => {
                        let root = h.add("root", TVI_ROOT, "Root", 100);
                        let kid1 = h.add("kid1", root, "Kid 1", 101);
                        let g1 = h.add("g1", kid1, "G 1", 102);
                        h.add("gg1", g1, "GG 1", 103);
                        h.add("g2", kid1, "G 2", 104);
                        let kid2 = h.add("kid2", root, "Kid 2", 105);
                        h.add("g3", kid2, "G 3", 106);
                        h.add("other", TVI_ROOT, "Other", 107);
                        for item in [root, kid1, g1, kid2] {
                            h.send(0x1102, TVE_EXPAND, item);
                        }
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after", root);
                        h.destroy();
                    }
                    "nested mixed collapsed" => {
                        let root = h.add("root", TVI_ROOT, "Root", 100);
                        let kid1 = h.add("kid1", root, "Kid 1", 101);
                        h.add("g1", kid1, "G 1", 102);
                        let kid2 = h.add("kid2", root, "Kid 2", 105);
                        h.add("g3", kid2, "G 3", 106);
                        h.send(0x1102, TVE_EXPAND, root);
                        h.send(0x1102, TVE_EXPAND, kid2);
                        h.send(0x1102, TVE_COLLAPSE, kid2);
                        h.status("before", root);
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.status("after", root);
                        h.destroy();
                    }
                    "refuse TVN_ITEMEXPANDINGA on expanded 0x60" => {
                        let root = h.add("root", TVI_ROOT, "Root", 100);
                        h.add("kid1", root, "Kid 1", 101);
                        h.add("kid2", root, "Kid 2", 102);
                        h.send(0x1102, TVE_EXPAND, root);
                        h.program.refuse = vec![-405];
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.program.refuse.clear();
                        h.status("after", root);
                        h.destroy();
                    }
                    "refuse TVN_ITEMEXPANDINGA on expanded 0x20" => {
                        let root = h.add_ex("root", TVI_ROOT, "Root", None, TVIS_EXPANDED, 100);
                        h.add("kid1", root, "Kid 1", 101);
                        h.add("kid2", root, "Kid 2", 102);
                        h.program.refuse = vec![-405];
                        h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                        h.program.refuse.clear();
                        h.status("after", root);
                        h.destroy();
                    }
                    "refuse TVN_ITEMEXPANDINGA on plain TVE_COLLAPSE 0x20" => {
                        let root = h.add_ex("root", TVI_ROOT, "Root", None, TVIS_EXPANDED, 100);
                        h.add("kid1", root, "Kid 1", 101);
                        h.program.refuse = vec![-405];
                        h.sendp_expand(TVE_COLLAPSE, root);
                        h.program.refuse.clear();
                        h.status("after", root);
                        h.destroy();
                    }
                    _ => panic!("unexpected block: {name}"),
                }
                assert_eq!(h.out, *win, "v6={v6} ptr={ptr_size} {name}");
            }

            // User-initiated collapse (`!by_message`, e.g. Left key) DOES send
            // TVN_ITEMEXPANDINGA, and returning non-zero cancels the collapse.
            let ctx = ApiContext::default();
            let mut h = Harness::new(&ctx, ptr_size, v6);
            let root = h.add("root", TVI_ROOT, "Root", 100);
            h.add("kid1", root, "Kid 1", 101);
            h.send(0x1102, TVE_EXPAND, root);
            h.send(0x110B, 9, root);
            h.out.clear();
            h.program.refuse = vec![-405];
            h.send(user::WM_KEYDOWN, 0x25, 0);
            assert_eq!(h.program.send(0x1127, root, TVIS_EXPANDED), TVIS_EXPANDED);
            assert_eq!(h.program.names(root), ["Kid 1"]);
        }
    }
}

/// All seventeen `selection:` blocks of `tve2977.c` (selection on none,
/// siblings, the item itself, direct children, only child, grandchildren,
/// refusing `TVN_SELCHANGINGA`, plain `TVE_COLLAPSE`, drop target, insert
/// mark, horizontal scroll bar and Unicode `TVN_DELETEITEMW`).
#[test]
fn tve_collapsereset_selection_drop_insert_mark_and_scroll_match_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let all = blocks(oracle, "selection:");
        assert_eq!(all.len(), 17);
        for ptr_size in [4, 8] {
            for &(name, ref win) in &all {
                let ctx = ApiContext::default();
                let mut h = Harness::new(&ctx, ptr_size, v6);
                if name == "sel only child" {
                    let root = h.add("root", TVI_ROOT, "Root", 100);
                    let only = h.add("only", root, "Only", 101);
                    h.add("last", TVI_ROOT, "Last", 201);
                    h.send(0x1102, TVE_EXPAND, root);
                    h.send(0x110B, 9, only);
                    h.out.push("    ready".into());
                    h.status("before", root);
                    h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                    h.status("after", root);
                    h.destroy();
                } else if name == "drop, insert mark, scroll and unicode" {
                    let root = h.add("root", TVI_ROOT, "Root", 100);
                    let kid1 = h.add(
                        "kid1",
                        root,
                        "A very wide child label that forces a horizontal scroll bar in a 220px tree view window easily",
                        101,
                    );
                    let kid2 = h.add("kid2", root, "Kid 2", 102);
                    h.send(0x1102, TVE_EXPAND, root);
                    h.send(0x110B, 8, kid2);
                    assert_eq!(h.send(0x111A, 1, kid1), 1);
                    let before_scroll = style(&ctx, h.program.hwnd) & (user::WS_HSCROLL | user::WS_VSCROLL);
                    h.out.push(format!("    before style scroll {before_scroll:x}"));
                    h.status("before", root);
                    h.send(0x2005, 1, 0); // CCM_SETUNICODEFORMAT(TRUE)
                    h.sendp_expand(TVE_COLLAPSE | TVE_COLLAPSERESET, root);
                    let after_scroll = style(&ctx, h.program.hwnd) & (user::WS_HSCROLL | user::WS_VSCROLL);
                    h.out.push(format!("    after style scroll {after_scroll:x}"));
                    h.status("after", root);
                    assert_eq!(with_tree(&ctx, h.program.hwnd, |t| t.insert_mark), 0);
                    h.destroy();
                } else {
                    let parts: Vec<&str> = name.strip_prefix("sel ").unwrap().split(", ").collect();
                    let which = parts[0];
                    let how = u32::from_str_radix(parts[1].strip_prefix("how 0x").unwrap(), 16).unwrap();
                    let kid1_open = parts[2] == "kid1 open";
                    let root_mode = match parts[3] {
                        "root 0x60" => 0,
                        "root 0x20" => 1,
                        "root 0x40" => 2,
                        other => panic!("unexpected root mode: {other}"),
                    };
                    let refuse = parts.get(4).is_some_and(|&p| p == "refuse selchanging");

                    let first = h.add("first", TVI_ROOT, "First", 200);
                    let root = h.add_ex("root", TVI_ROOT, "Root", None, if root_mode == 1 { TVIS_EXPANDED } else { 0 }, 100);
                    let kid1 = h.add("kid1", root, "Kid 1", 101);
                    let leaf = h.add("leaf", kid1, "Leaf", 102);
                    let kid2 = h.add("kid2", root, "Kid 2", 103);
                    let last = h.add("last", TVI_ROOT, "Last", 201);
                    if root_mode != 1 {
                        h.send(0x1102, TVE_EXPAND, root);
                    }
                    if kid1_open {
                        h.send(0x1102, TVE_EXPAND, kid1);
                    }
                    let sel = match which {
                        "none" => 0,
                        "first" => first,
                        "root" => root,
                        "kid1" => kid1,
                        "leaf" => leaf,
                        "kid2" | "kid2_state" => kid2,
                        "last" => last,
                        other => panic!("unexpected sel: {other}"),
                    };
                    if sel != 0 {
                        h.send(0x110B, 9, sel);
                    }
                    if root_mode == 2 {
                        h.send(0x1102, TVE_COLLAPSE, root);
                        if which == "kid2_state" {
                            h.set_state(root, TVIS_SELECTED, 0);
                            h.send(0x110B, 9, 0);
                            h.set_state(kid2, TVIS_SELECTED, TVIS_SELECTED);
                        }
                    }
                    h.out.push("    ready".into());
                    h.status("before", root);
                    if refuse {
                        h.program.refuse = vec![-401];
                    }
                    h.sendp_expand(how, root);
                    h.program.refuse.clear();
                    h.status("after", root);
                    h.destroy();
                }
                assert_eq!(h.out, *win, "v6={v6} ptr={ptr_size} {name}");
            }
        }
    }
}
