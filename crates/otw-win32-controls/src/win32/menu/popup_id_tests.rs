//! Items made with MF_POPUP or MIIM_SUBMENU and a number, a destroyed menu,
//! a window, NULL, the menu itself or another menu, and separators, against
//! Windows' answers to `popid2720.c` (testdata/popid2720-windows.txt, parts
//! `state` and `itself`), called as a 32-bit and as a 64-bit program calls
//! (#2720, #2726). What choosing one sends: `user/popid2720_tests.rs`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::iteminfo::{mii, set_mii};
use crate::win32::gui2261b_lines::{api, both, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestWindow};

const ORACLE: &str = include_str!("../testdata/popid2720-windows.txt");
const WND: u32 = 0x5010;
const TEXT: u32 = 0x2_0000;
const INFO: u32 = 0x2_1000;
const OUT: u32 = 0x2_2000;
const BY_POSITION: u32 = 0x400;

struct Probe {
    ctx: ApiContext,
    memory: Sparse,
    sub: u32,
    dead: u32,
    itself: u32,
    /// The submenu `fresh` gave its first item (0: none).
    own: u32,
    /// Another popup menu `itself` made (0: none).
    made: u32,
}

impl Probe {
    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        api(&self.ctx, &mut self.memory, "USER32.dll", name, args)
    }

    /// `text` as `name` (an A or a W function) takes it.
    fn text(&mut self, name: &str, text: &str) -> u32 {
        let bytes = crate::win32::nt6::testing::guest_string(name, text);
        self.memory.write_bytes(TEXT, &bytes).unwrap();
        TEXT
    }

    fn append(&mut self, menu: u32, flags: u32, id: u32, text: &str) {
        let text = self.text("AppendMenuW", text);
        assert_eq!(self.call("AppendMenuW", &[menu, flags, id, text]), 1);
    }

    fn fresh(&mut self, submenu: bool) -> u32 {
        let menu = self.call("CreatePopupMenu", &[]);
        self.itself = menu;
        self.own = 0;
        self.made = 0;
        if submenu {
            let own = self.call("CreatePopupMenu", &[]);
            self.append(own, 0, 0x99, "in");
            self.append(menu, 0x10, own, "old");
            self.own = own;
        } else {
            self.append(menu, 0, 0x77, "old");
        }
        self.append(menu, 0, 0x88, "last");
        menu
    }

    /// The probe's name of a value; "H": a handle it had no name for.
    fn say(&self, value: u32) -> String {
        match value {
            0 => "0".into(),
            v if v == self.sub => "SUB".into(),
            v if v == self.dead => "DEAD".into(),
            v if v == self.itself => "ITSELF".into(),
            v if v == self.own => "H".into(),
            v if v == self.made => "NEW".into(),
            WND => "WND".into(),
            v => format!("{v:x}"),
        }
    }

    fn info(&mut self, mask: u32, value: u32) {
        let size = crate::win32::x64::MENUITEMINFO.size(self.memory.ptr_size() == 8);
        self.memory.write_bytes(INFO, &[0; 80]).unwrap();
        for (index, field) in [(0, size), (1, mask), (4, 0x55), (5, value)] {
            set_mii(&mut self.memory, INFO, index, field);
        }
        let text = self.text("W", "new");
        set_mii(&mut self.memory, INFO, 9, text);
    }

    fn item(&mut self, menu: u32, at: u32) -> String {
        let state = self.call("GetMenuState", &[menu, at, BY_POSITION]);
        let id = self.call("GetMenuItemID", &[menu, at]);
        let sub = self.call("GetSubMenu", &[menu, at]);
        if sub != 0 && ![self.sub, self.dead, self.itself, self.own, WND].contains(&sub) {
            self.made = sub;
        }
        self.info(0x2 | 0x4 | 0x100 | 0x1 | 0x40, 0);
        set_mii(&mut self.memory, INFO, 9, OUT);
        set_mii(&mut self.memory, INFO, 10, 32);
        let ok = self.call("GetMenuItemInfoW", &[menu, at, 1, INFO]);
        let [kind, fstate, wid, hsub] = [2, 3, 4, 5].map(|index| mii(&mut self.memory, INFO, index));
        let text = crate::win32::nt6::testing::read_wide(&mut self.memory, OUT);
        format!("  item: state={state:x} id={} sub={} info={ok} type={kind:x} fstate={fstate:x} wid={} hsub={} text={text}", self.say(id), self.say(sub), self.say(wid), self.say(hsub))
    }

    /// A section: its title without the answer, and the lines printed.
    fn section(&mut self, title: &str) -> Vec<String> {
        let (values, given) = [("number 10 grayed+checked ", 0x10), ("number 10 ", 0x10), ("number 12345678 ", 0x1234_5678), ("destroyed ", self.dead), ("window ", WND), ("null ", 0), ("real ", self.sub), ("itself ", 0)]
            .into_iter()
            .find(|v| title.starts_with(v.0))
            .unwrap_or_else(|| panic!("{title}"));
        let extra = if values.contains("grayed") { 0x9 } else { 0 };
        let mut words = title[values.len()..].split(' ');
        let (name, how) = (words.next().unwrap(), words.next().unwrap_or(""));
        let modifies = name.starts_with("ModifyMenu") || name.starts_with("SetMenuItemInfo");
        let menu = self.fresh(modifies && how == "submenu");
        let value = if values == "itself " { menu } else { given };
        let flags = 0x10 | extra;
        let mut args = match name {
            "AppendMenuA" | "AppendMenuW" => vec![menu, flags, value],
            "InsertMenuA" | "InsertMenuW" | "ModifyMenuA" | "ModifyMenuW" => vec![menu, 0, BY_POSITION | flags, value],
            _ => vec![menu, 0, 1],
        };
        args.push(if name.contains("MenuItem") {
            let mask = match (how, modifies) {
                ("id+submenu", _) => 0x2 | 0x4 | 0x40,
                (_, false) => 0x4 | 0x40,
                _ => 0x4,
            };
            self.info(mask, value);
            INFO
        } else {
            self.text(name, "new")
        });
        self.ctx.shared.borrow_mut().last_error = 0;
        let answer = self.call(name, &args);
        let error = self.ctx.shared.borrow().last_error;
        let count = self.call("GetMenuItemCount", &[menu]);
        let mut lines = vec![format!("## {title} = {answer} err={error} count={count}")];
        lines.push(self.item(menu, if name.starts_with("AppendMenu") { 2 } else { 0 }));
        if name == "AppendMenuW" {
            let [of_value, of_77, of_55] = [value, 0x77, 0x55].map(|id| self.call("GetMenuState", &[menu, id, 0]));
            lines.push(format!("  by command: state(value)={of_value:x} state(77)={of_77:x} state(55)={of_55:x}"));
        }
        lines
    }
}

fn probe((ctx, memory): (ApiContext, Sparse)) -> Probe {
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: WND, ..Default::default() });
    let mut p = Probe { ctx, memory, sub: 0, dead: 0, itself: 0, own: 0, made: 0 };
    p.sub = p.call("CreatePopupMenu", &[]);
    let sub = p.sub;
    p.append(sub, 0, 0x31, "leaf");
    let dead = p.call("CreatePopupMenu", &[]);
    assert_eq!(p.call("DestroyMenu", &[dead]), 1);
    p.dead = dead;
    p
}

/// A kept line with the handles the probe had no name for (five or six
/// hex digits) as "NEW" for a new submenu and "H" for another handle.
fn compared(line: &str) -> String {
    let unnamed = |v: &str| (5..=6).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_hexdigit());
    let made = line.split(' ').find_map(|w| w.strip_prefix("sub=")).filter(|v| unnamed(v));
    let word = |w: &str| match w.split_once('=') {
        Some((key @ ("id" | "sub" | "wid" | "hsub"), v)) if Some(v) == made => format!("{key}=NEW"),
        Some((key @ ("id" | "sub" | "wid" | "hsub"), v)) if unnamed(v) => format!("{key}=H"),
        _ => w.to_string(),
    };
    line.split(' ').map(word).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_number_for_a_submenu_is_a_commands_id_as_on_windows() {
    let part: Vec<&str> = ORACLE.lines().skip_while(|l| *l != "#### state").skip(1).take_while(|l| !l.starts_with("#### ")).collect();
    let sections: Vec<&[&str]> = part.chunk_by(|_, next| !next.starts_with("## ")).collect();
    assert_eq!(sections.len(), 35);
    let mut wrong = Vec::new();
    for bits in both() {
        let mut p = probe(bits);
        for lines in &sections {
            let title = lines[0].strip_prefix("## ").unwrap().split(" = ").next().unwrap();
            let windows: Vec<String> = lines.iter().map(|l| compared(l)).collect();
            let otw = p.section(title);
            if otw != windows {
                wrong.push(format!("{} bytes a pointer\n  OTW:\n{}\n  Windows:\n{}", p.memory.ptr_size(), otw.join("\n"), windows.join("\n")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A menu given itself as a submenu gets another, new and empty popup
/// menu, while its item's ID is still its own handle (#2726, `#### itself`
/// of `popid2720.c`).
#[test]
fn a_menu_given_itself_as_a_submenu_gets_a_new_empty_menu_as_on_windows() {
    let part: Vec<&str> = ORACLE.lines().skip_while(|l| *l != "#### itself").skip(1).take_while(|l| !l.starts_with("#### ")).collect();
    let sections: Vec<&[&str]> = part.chunk_by(|_, next| !next.starts_with("## ")).collect();
    assert_eq!(sections.len(), 12);
    let mut wrong = Vec::new();
    for bits in both() {
        let mut p = probe(bits);
        for lines in &sections {
            let title = lines[0].strip_prefix("## ").unwrap().split(" = ").next().unwrap();
            let windows: Vec<String> = lines.iter().map(|l| compared(l)).collect();
            let otw = p.section(title);
            if otw != windows {
                wrong.push(format!("{} bytes a pointer\n  OTW:\n{}\n  Windows:\n{}", p.memory.ptr_size(), otw.join("\n"), windows.join("\n")));
            } else {
                assert_ne!(p.made, 0, "{title}");
                assert_eq!((p.call("IsMenu", &[p.made]), p.call("GetMenuItemCount", &[p.made])), (1, 0), "{title}");
                assert_eq!(p.call("DestroyMenu", &[p.itself]), 1, "{title}");
                assert_eq!((p.call("IsMenu", &[p.itself]), p.call("IsMenu", &[p.made])), (0, 0), "{title}: dropped with its menu");
            }
        }
        // By command inside a submenu: the submenu's handle, not the bar's,
        // is itself, and a failed ModifyMenu or SetMenuItemInfo makes none.
        let bar = p.call("CreateMenu", &[]);
        let child = p.call("CreatePopupMenu", &[]);
        p.append(child, 0, 0x77, "in");
        p.append(bar, 0x10, child, "File");
        let text = p.text("W", "self");
        assert_eq!(p.call("ModifyMenuW", &[bar, 0x77, 0x10, child, text]), 1);
        let made = p.call("GetSubMenu", &[child, 0]);
        assert!(made != 0 && made != child && made != bar);
        assert_eq!((p.call("IsMenu", &[made]), p.call("GetMenuItemCount", &[made])), (1, 0));
        let menus_before = p.ctx.shared.borrow().gui.menus.len();
        assert_eq!(p.call("ModifyMenuW", &[child, 99, BY_POSITION | 0x10, child, text]), 0);
        p.info(0x4, child);
        assert_eq!(p.call("SetMenuItemInfoW", &[child, 99, 1, INFO]), 0);
        assert_eq!(p.ctx.shared.borrow().gui.menus.len(), menus_before, "a failed call makes no menu");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// AppendMenu, InsertMenu and ModifyMenu with MF_SEPARATOR disable the
/// separator (`GetMenuState` 0x803, `GetMenuItemInfo` fState 3, #2726).
#[test]
fn a_separator_is_disabled_in_append_insert_and_modify_menu() {
    const SEPARATOR: u32 = 0x800;
    for bits in both() {
        let mut p = probe(bits);
        let menu = p.fresh(false);
        p.ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(p.call("AppendMenuW", &[menu, 0x10 | SEPARATOR, 0x1234, 0]), 1);
        assert_eq!(p.ctx.shared.borrow().last_error, 1401);
        assert_eq!(p.item(menu, 2), "  item: state=803 id=1234 sub=0 info=1 type=800 fstate=3 wid=1234 hsub=0 text=");

        let menu = p.fresh(false);
        p.ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(p.call("AppendMenuW", &[menu, SEPARATOR, 0, 0]), 1);
        assert_eq!(p.ctx.shared.borrow().last_error, 0);
        assert_eq!(p.item(menu, 2), "  item: state=803 id=0 sub=0 info=1 type=800 fstate=3 wid=0 hsub=0 text=");

        assert_eq!(p.call("AppendMenuA", &[menu, SEPARATOR, 0, 0]), 1);
        assert_eq!(p.item(menu, 3), "  item: state=803 id=0 sub=0 info=1 type=800 fstate=3 wid=0 hsub=0 text=");
        assert_eq!(p.call("InsertMenuW", &[menu, 0, BY_POSITION | SEPARATOR, 0, 0]), 1);
        assert_eq!(p.item(menu, 0), "  item: state=803 id=0 sub=0 info=1 type=800 fstate=3 wid=0 hsub=0 text=");
        assert_eq!(p.call("InsertMenuA", &[menu, 0, BY_POSITION | SEPARATOR, 0, 0]), 1);
        assert_eq!(p.item(menu, 0), "  item: state=803 id=0 sub=0 info=1 type=800 fstate=3 wid=0 hsub=0 text=");

        let menu = p.fresh(false);
        assert_eq!(p.call("ModifyMenuW", &[menu, 0, BY_POSITION | SEPARATOR, 0, 0]), 1);
        assert_eq!(p.item(menu, 0), "  item: state=803 id=0 sub=0 info=1 type=800 fstate=3 wid=0 hsub=0 text=");
        assert_eq!(p.call("ModifyMenuA", &[menu, 1, BY_POSITION | SEPARATOR, 0, 0]), 1);
        assert_eq!(p.item(menu, 1), "  item: state=803 id=0 sub=0 info=1 type=800 fstate=3 wid=0 hsub=0 text=");
        let text = p.text("W", "again");
        assert_eq!(p.call("ModifyMenuW", &[menu, 0, BY_POSITION, 0x66, text]), 1);
        assert_eq!(p.item(menu, 0), "  item: state=0 id=66 sub=0 info=1 type=0 fstate=0 wid=66 hsub=0 text=again");
    }
}

/// ModifyMenu without MF_POPUP keeps an item's submenu and takes the ID
/// (popid2720.c, `ModifyMenuW MF_STRING of a submenu's item`: state=110,
/// wid=66); an item made with a number has none to keep. Such a command is
/// found by its number: checked, disabled and deleted (`CheckMenuItem
/// 1234`, state=9).
#[test]
fn a_command_made_with_mf_popup_is_a_command_from_then_on() {
    for bits in both() {
        let mut p = probe(bits);
        let menu = p.fresh(true);
        let text = p.text("W", "newer");
        assert_eq!(p.call("ModifyMenuW", &[menu, 0, BY_POSITION, 0x66, text]), 1);
        assert_eq!(p.item(menu, 0), "  item: state=110 id=ffffffff sub=H info=1 type=0 fstate=0 wid=66 hsub=H text=newer");
        p.append(menu, 0x10, 0x1234, "new");
        let text = p.text("W", "newer");
        assert_eq!(p.call("ModifyMenuW", &[menu, 2, BY_POSITION, 0x66, text]), 1);
        assert_eq!(p.item(menu, 2), "  item: state=0 id=66 sub=0 info=1 type=0 fstate=0 wid=66 hsub=0 text=newer");
        p.append(menu, 0x10, 0x1234, "new");
        assert_eq!((p.call("CheckMenuItem", &[menu, 0x1234, 8]), p.call("EnableMenuItem", &[menu, 0x1234, 1])), (0, 0));
        assert_eq!(p.item(menu, 3), "  item: state=9 id=1234 sub=0 info=1 type=0 fstate=9 wid=1234 hsub=0 text=new");
        assert_eq!((p.call("DeleteMenu", &[menu, 0x1234, 0]), p.call("GetMenuItemCount", &[menu])), (1, 3));
    }
}

/// A separator is disabled however it was made, stays one until it is
/// given something to show, and stays disabled then (`rev2806.c
/// separators`: each way to make an item, each change by
/// SetMenuItemInfo, and a text after that).
#[test]
fn a_separators_state_follows_its_type_as_on_windows() {
    let measured: Vec<&str> = include_str!("../../../../otw-win32-core/src/win32/testdata/rev2806-windows.txt").lines().filter(|l| l.starts_with("separators ")).collect();
    for bits in both() {
        let mut p = probe(bits);
        let mut ours = Vec::new();
        for made in ["appended", "inserted", "nothing to show", "a string", "a string checked"] {
            for (name, mask, kind) in [("STRING", 0x40, 0), ("FTYPE and STRING", 0x140, 0), ("TYPE string", 0x10, 0), ("FTYPE string", 0x100, 0), ("FTYPE separator", 0x100, 0x800), ("TYPE separator", 0x10, 0x800)] {
                let menu = p.call("CreatePopupMenu", &[]);
                match made {
                    "appended" => assert_eq!(p.call("AppendMenuW", &[menu, 0x800, 0, 0]), 1),
                    "inserted" | "nothing to show" => {
                        p.info(if made == "inserted" { 0x100 } else { 0x2 }, 0);
                        set_mii(&mut p.memory, INFO, 2, if made == "inserted" { 0x800 } else { 0 });
                        assert_eq!(p.call("InsertMenuItemW", &[menu, 99, 1, INFO]), 1);
                    }
                    _ => p.append(menu, if made == "a string" { 0 } else { 8 }, 5, "was"),
                }
                let before = p.call("GetMenuState", &[menu, 0, BY_POSITION]);
                p.info(mask, 0);
                set_mii(&mut p.memory, INFO, 2, kind);
                let ret = p.call("SetMenuItemInfoW", &[menu, 0, 1, INFO]);
                let after = p.call("GetMenuState", &[menu, 0, BY_POSITION]);
                p.info(0x140, 0);
                assert_eq!(p.call("SetMenuItemInfoW", &[menu, 0, 1, INFO]), 1);
                let again = p.call("GetMenuState", &[menu, 0, BY_POSITION]);
                ours.push(format!("separators {made}, {name}: {before:x} ret {ret} {after:x} text again {again:x}"));
            }
        }
        assert_eq!(ours, measured);
    }
}

/// A popup is found by the ID it was given, not by its submenu's handle,
/// and only when no command has the ID; an item found by command from the
/// bar and given the menu it is in gets a new one (`rev2806.c menus`).
#[test]
fn a_popup_is_found_by_the_id_it_was_given_as_on_windows() {
    let measured: Vec<&str> = include_str!("../../../../otw-win32-core/src/win32/testdata/rev2806-windows.txt").lines().filter(|l| l.starts_with("menus ")).collect();
    for bits in both() {
        let mut p = probe(bits);
        let sub = p.call("CreatePopupMenu", &[]);
        p.append(sub, 0, 0x31, "leaf");
        let menu = p.call("CreatePopupMenu", &[]);
        p.info(0x2 | 0x4 | 0x40, sub);
        assert_eq!(p.call("InsertMenuItemW", &[menu, 99, 1, INFO]), 1);
        let (by_id, by_menu) = (p.call("GetMenuState", &[menu, 0x55, 0]), p.call("GetMenuState", &[menu, sub, 0]));
        p.append(menu, 0x8, 0x55, "after");
        let after = p.call("GetMenuState", &[menu, 0x55, 0]);

        let (bar, child) = (p.call("CreateMenu", &[]), p.call("CreatePopupMenu", &[]));
        p.append(child, 0, 0x77, "in");
        p.append(bar, 0x10, child, "File");
        p.ctx.shared.borrow_mut().last_error = 0;
        let text = p.text("W", "self");
        let ret = p.call("ModifyMenuW", &[bar, 0x77, 0x10, child, text]);
        let error = p.ctx.shared.borrow().last_error;
        let got = p.call("GetSubMenu", &[child, 0]);
        let named = if got == 0 { "none" } else if got == child { "itself" } else if got == bar { "bar" } else { "new" };
        for ours in [
            format!("menus popup with an ID: by the ID {by_id:x}, by its menu {by_menu:x}"),
            format!("menus and a command of the ID after it: {after:x}"),
            format!("menus the item's own menu by command from the bar: ret {ret} err {error} sub {named}"),
        ] {
            assert!(measured.contains(&ours.as_str()), "not as on Windows: {ours}");
        }
    }
}

/// A popup's ID is its menu's handle now: the window menu's preparation
/// (which goes by the IDs) leaves its flags, CheckMenuRadioItem passes it
/// by.
#[test]
fn a_popups_id_is_no_command_to_the_window_menu_or_a_radio_group() {
    for bits in both() {
        let mut p = probe(bits);
        p.ctx.shared.borrow_mut().gui.window_mut(WND).unwrap().style = 0x10CF_0000;
        let system = p.call("GetSystemMenu", &[WND, 0]);
        let sub = p.sub;
        p.append(system, 0x10 | 0x1, sub, "More");
        let last = p.call("GetMenuItemCount", &[system]) - 1;
        assert!(super::super::prepare_sys_menu(&p.ctx, WND).is_some());
        assert_eq!(p.call("GetMenuState", &[system, last, BY_POSITION]) & 0xFF, 0x11, "still a disabled popup");
        assert_eq!(p.call("CheckMenuRadioItem", &[system, 1, 0xEFFF, 1, 0]), 1);
        assert_eq!(p.call("GetMenuState", &[system, last, BY_POSITION]) & 0xFF, 0x11);
    }
}
