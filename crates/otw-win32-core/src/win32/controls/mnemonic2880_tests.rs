//! What Alt+letter does in a dialog (#2880), replaying
//! `scripts/windows-oracle/mnemonic2880.c` (run 52601300839, Server 2025
//! and 2022, x64 and x86), and the wizard it was found on: a custom page
//! whose message loop runs inside the click that opened it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::*;
use super::*;
use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};

const ORACLE: &str = include_str!("testdata/mnemonic2880-windows.txt");
/// The top window, and the page in it; a control is `BASE` + its id.
const TOP: u32 = 0x20;
const PAGE: u32 = 0x40;
const BASE: u32 = 0x100;
const SUB_PROC: u32 = 0x40_9100;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const BM_SETSTATE: u32 = 0xF3;
const BM_SETSTYLE: u32 = 0xF4;
const BM_CLICK: u32 = 0xF5;

const HIDDEN: u32 = 1;
const DISABLED: u32 = 2;
const OUTER: u32 = 4;
const PUSH: u32 = WS_TABSTOP;
const CHECK: u32 = WS_TABSTOP | 3;
const OWNER: u32 = WS_TABSTOP | 0xB;
const GROUP: u32 = 7;
const NOPREFIX: u32 = 0x80;
const WS_EX_CONTROLPARENT: u32 = 0x0001_0000;
const WS_DISABLED: u32 = 0x0800_0000;

/// Rounds Windows does otherwise than OTW, not this issue's: a hidden
/// control's mnemonic counts there, a child window without
/// WS_EX_CONTROLPARENT is not looked into, and a disabled page is.
const NOT_FOLLOWED: [&str; 10] = [
    "check-hidden", "label-hidden", "outer-button-hidden", "x-push-hidden", "x-check-hidden", "plain-push-hidden", "plain-hidden-first", "page-plain", "x-box", "page-disabled",
];

/// Id, class, style, text and flags of a control of a case.
type Extra = (u32, &'static str, u32, &'static str, u32);

struct Case {
    name: &'static str,
    extra: &'static [Extra],
    focus: u32,
    /// The probe's `page_style`: 3 and 4 are a child that is no dialog.
    page: u32,
    page_flags: u32,
    key: char,
    plain: bool,
}

const fn case(name: &'static str, extra: &'static [Extra]) -> Case {
    Case { name, extra, focus: 1, page: 0, page_flags: 0, key: 'i', plain: false }
}

const fn x(name: &'static str, extra: &'static [Extra]) -> Case {
    Case { key: 'x', ..case(name, extra) }
}

const DETAILS: &[Extra] = &[(10, "Button", CHECK, "Show &installation details", 0)];
const XCHECK: &[Extra] = &[(10, "Button", CHECK, "&Xtra", 0)];

fn cases() -> Vec<Case> {
    vec![
        case("alone", &[]),
        Case { focus: 3, ..case("alone-from-back", &[]) },
        case("check", DETAILS),
        Case { focus: 3, ..case("check-from-back", DETAILS) },
        Case { focus: 10, ..case("check-focused", DETAILS) },
        case("check-hidden", &[(10, "Button", CHECK, "Show &installation details", HIDDEN)]),
        case("check-disabled", &[(10, "Button", CHECK, "Show &installation details", DISABLED)]),
        case("two-checks", &[(10, "Button", CHECK, "&Icons", 0), (11, "Button", CHECK, "&Items", 0)]),
        case("label-edit", &[(10, "Static", 0, "&Items:", 0), (11, "Edit", WS_TABSTOP, "", 0)]),
        case("label-alone", &[(10, "Static", 0, "&Items:", 0)]),
        Case { focus: 3, ..case("label-alone-from-back", &[(10, "Static", 0, "&Items:", 0)]) },
        case("label-noprefix", &[(10, "Static", NOPREFIX, "&Items:", 0)]),
        case("label-noprefix-edit", &[(10, "Static", NOPREFIX, "&Items:", 0), (11, "Edit", WS_TABSTOP, "", 0)]),
        case("label-hidden", &[(10, "Static", 0, "&Items:", HIDDEN), (11, "Edit", WS_TABSTOP, "", 0)]),
        case("label-disabled", &[(10, "Static", 0, "&Items:", DISABLED), (11, "Edit", WS_TABSTOP, "", 0)]),
        case("group", &[(10, "Button", GROUP, "&Info", 0)]),
        case("group-check", &[(10, "Button", GROUP, "&Info", 0), (11, "Button", CHECK, "Other", 0)]),
        case("edit-text", &[(10, "Edit", WS_TABSTOP, "&Install", 0)]),
        case("outer-button-before", &[(10, "Button", PUSH, "&Ignore", OUTER)]),
        case("outer-button-hidden", &[(10, "Button", PUSH, "&Ignore", OUTER | HIDDEN)]),
        case("outer-button-disabled", &[(10, "Button", PUSH, "&Ignore", OUTER | DISABLED)]),
        case("outer-label", &[(10, "Static", 0, "&Items:", OUTER)]),
        Case { page_flags: HIDDEN, ..case("page-hidden", DETAILS) },
        Case { page_flags: DISABLED, ..case("page-disabled", DETAILS) },
        Case { page: 1, ..case("page-plain", DETAILS) },
        Case { page: 2, ..case("page-controlparent", DETAILS) },
        x("x-push-outer", &[(10, "Button", PUSH, "&Xtra", OUTER)]),
        x("x-push-page", &[(10, "Button", PUSH, "&Xtra", 0)]),
        Case { focus: 10, ..x("x-push-focused", &[(10, "Button", PUSH, "&Xtra", 0)]) },
        x("x-push-hidden", &[(10, "Button", PUSH, "&Xtra", HIDDEN)]),
        x("x-check", XCHECK),
        Case { focus: 10, ..x("x-check-focused", XCHECK) },
        x("x-check-hidden", &[(10, "Button", CHECK, "&Xtra", HIDDEN)]),
        x("x-radio", &[(10, "Button", WS_TABSTOP | 9, "&Xtra", 0)]),
        x("x-3state", &[(10, "Button", WS_TABSTOP | 6, "&Xtra", 0)]),
        x("x-owner", &[(10, "Button", OWNER, "&Xtra", 0)]),
        x("x-label-check", &[(10, "Static", 0, "&Xtra", 0), (11, "Button", CHECK, "Other", 0)]),
        x("x-label-push", &[(10, "Static", 0, "&Xtra", 0), (11, "Button", PUSH, "Other", 0)]),
        x("x-label-disabled-next", &[(10, "Static", 0, "&Xtra", 0), (11, "Button", CHECK, "Other", DISABLED), (12, "Edit", WS_TABSTOP, "", 0)]),
        x("x-label-hidden-next", &[(10, "Static", 0, "&Xtra", 0), (11, "Edit", WS_TABSTOP, "", HIDDEN), (12, "Edit", WS_TABSTOP, "", 0)]),
        x("x-label-no-tabstop-next", &[(10, "Static", 0, "&Xtra", 0), (11, "Button", 3, "Other", 0), (12, "Edit", WS_TABSTOP, "", 0)]),
        x("x-two-push", &[(10, "Button", PUSH, "&Xa", 0), (11, "Button", PUSH, "&Xb", 0)]),
        x("x-two-check", &[(10, "Button", CHECK, "&Xa", 0), (11, "Button", CHECK, "&Xb", 0)]),
        x("x-check-push", &[(10, "Button", CHECK, "&Xa", 0), (11, "Button", PUSH, "&Xb", 0)]),
        x("x-owner-check", &[(10, "Button", OWNER, "&Xa", 0), (11, "Button", CHECK, "&Xb", 0)]),
        x("x-none", &[]),
        Case { page: 3, ..x("x-box", XCHECK) },
        Case { page: 4, ..x("x-box-controlparent", XCHECK) },
        Case { plain: true, ..case("plain-alone", &[]) },
        Case { plain: true, ..x("plain-push", &[(10, "Button", PUSH, "&Xtra", OUTER)]) },
        Case { plain: true, ..x("plain-push-hidden", &[(10, "Button", PUSH, "&Xtra", OUTER | HIDDEN)]) },
        Case { plain: true, ..x("plain-hidden-first", &[(10, "Button", PUSH, "&Xa", OUTER | HIDDEN), (11, "Button", PUSH, "&Xb", OUTER)]) },
        Case { plain: true, ..x("plain-check", &[(10, "Button", CHECK, "&Xtra", OUTER)]) },
    ]
}

/// The probe's windows, and what its controls and dialogs were sent.
struct Wizard {
    ctx: ApiContext,
    memory: Sparse,
    line: String,
    x64: bool,
    /// The window procedure of each subclassed control.
    procs: Vec<(u32, u32)>,
    /// The first click of "Install" opens a page that runs a message loop
    /// in which Alt+I is typed, as NSIS does for a custom page.
    nested: bool,
    clicks: u32,
}

impl GuestMemory for Wizard {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_wide(func, &wide).map(|v| v as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let (hwnd, msg, wparam, lparam) = (args[0] as u32, args[1] as u32, args[2], args[3]);
        match func {
            PROGRAM_PROC => {
                if msg == WM_COMMAND && (wparam as u32) >> 16 == BN_CLICKED {
                    let w = wparam as u32;
                    self.line += &format!(" command={}/{}@{}", w & 0xFFFF, w >> 16, u32::from(hwnd != TOP));
                    self.clicks += 1;
                    if self.nested && self.clicks == 1 {
                        self.alt('i');
                    }
                    return Some(1);
                }
                Some(0)
            }
            SUB_PROC => {
                let name = match msg {
                    WM_SETFOCUS => Some("setfocus"),
                    WM_KILLFOCUS => Some("killfocus"),
                    BM_CLICK => Some("click"),
                    BM_SETCHECK => Some("setcheck"),
                    BM_SETSTATE => Some("setstate"),
                    BM_SETSTYLE => Some("setstyle"),
                    WM_LBUTTONDOWN => Some("down"),
                    WM_LBUTTONUP => Some("up"),
                    _ => None,
                };
                if let Some(name) = name {
                    self.line += &format!(" {}:{name}", hwnd - BASE);
                }
                let proc = self.procs.iter().find(|(h, _)| *h == hwnd).map(|(_, p)| *p)?;
                Some(self.user32("CallWindowProcA", &[u64::from(proc), u64::from(hwnd), u64::from(msg), wparam, lparam]))
            }
            other => panic!("unexpected proc {other:#x}"),
        }
    }
}

impl Wizard {
    fn new(case: &Case, x64: bool) -> Self {
        let ctx = with_controls();
        let dialog = |hwnd: u32| crate::win32::GuestWindow { hwnd, class: "#32770".into(), wndproc: DEF_DLG_PROC, dlg_proc: PROGRAM_PROC, visible: true, width: 600, height: 400, ..Default::default() };
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.uxtheme.themed = true;
            let mut top = dialog(TOP);
            if case.plain {
                (top.class, top.wndproc, top.dlg_proc) = ("Box".into(), PROGRAM_PROC, 0);
            }
            shared.gui.windows.push(top);
        }
        let outer = |e: &&Extra| case.plain || e.4 & OUTER != 0;
        let child = |e: &Extra| (BASE + e.0, e.1, e.2 | if e.4 & DISABLED != 0 { WS_DISABLED } else { 0 }, e.3, e.0, e.4 & HIDDEN == 0);
        let mut children: Vec<_> = case.extra.iter().filter(outer).map(child).collect();
        children.push((BASE + 3, "Button", PUSH, "< &Back", 3, true));
        children.push((BASE + 1, "Button", PUSH | 1, "&Install", 1, true));
        children.push((BASE + 2, "Button", PUSH, "Cancel", 2, true));
        if !case.plain {
            let flags = if case.page_flags & DISABLED != 0 { WS_DISABLED } else { 0 } | if case.page == 0 { DS_CONTROL } else { 0 };
            children.push((PAGE, "Page", flags, "", 0, case.page_flags & HIDDEN == 0));
        }
        add_children(&ctx, TOP, &children);
        if !case.plain {
            {
                let mut shared = ctx.shared.borrow_mut();
                let page = shared.gui.window_mut(PAGE).unwrap();
                (page.class, page.wndproc, page.dlg_proc) = if case.page >= 3 { ("Box".into(), PROGRAM_PROC, 0) } else { ("#32770".into(), DEF_DLG_PROC, PROGRAM_PROC) };
                if matches!(case.page, 0 | 2 | 4) {
                    page.ex_style |= WS_EX_CONTROLPARENT;
                }
            }
            add_children(&ctx, PAGE, &case.extra.iter().filter(|e| e.4 & OUTER == 0).map(child).collect::<Vec<_>>());
        }
        let mut wizard = Self { ctx, memory: Sparse::default(), line: String::new(), x64, procs: Vec::new(), nested: false, clicks: 0 };
        for w in wizard.ctx.shared.borrow_mut().gui.windows.iter_mut().filter(|w| w.hwnd >= BASE) {
            wizard.procs.push((w.hwnd, w.wndproc));
            if w.disabled || w.style & WS_DISABLED != 0 {
                w.disabled = true;
            }
            w.wndproc = SUB_PROC;
        }
        if case.page_flags & DISABLED != 0 {
            wizard.ctx.shared.borrow_mut().gui.window_mut(PAGE).unwrap().disabled = true;
        }
        let ctx = wizard.ctx.clone();
        set_focus(&ctx, &mut wizard, BASE + case.focus);
        wizard.line.clear();
        wizard
    }

    fn user32(&mut self, name: &str, args: &[u64]) -> u64 {
        let (ctx, x64) = (self.ctx.clone(), self.x64);
        let outcome = SystemCalls::call(&ctx, self, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), x64), 0)
            .unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn focus_id(&self) -> u32 {
        self.ctx.shared.borrow().gui.focus_hwnd.saturating_sub(BASE)
    }

    fn alt(&mut self, key: char) {
        let ctx = self.ctx.clone();
        let hwnd = ctx.shared.borrow().gui.focus_hwnd;
        assert!(is_dialog_message(&ctx, self, TOP, GuestMessage { hwnd, message: WM_SYSCHAR, wparam: key as u32, lparam: 0x2000_0001 }));
    }

    /// One press, as the probe prints it.
    fn press(&mut self, number: u32, key: char) -> String {
        self.line = format!(" press{number}");
        self.alt(key);
        let mut line = std::mem::take(&mut self.line);
        line += &format!(" focus={} taken=1", self.focus_id());
        for id in 10..=12 {
            let hwnd = BASE + id;
            if self.ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.class == "Button") && self.user32("SendMessageW", &[u64::from(hwnd), u64::from(BM_GETCHECK), 0, 0]) != 0 {
                line += &format!(" checked={id}");
            }
        }
        self.line.clear();
        line
    }
}

/// The probe's lines of one case: its focus and its two presses.
fn measured(name: &str) -> Vec<&'static str> {
    let head = format!("case {name} made ");
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with(&head));
    let first = lines.next().unwrap_or_else(|| panic!("{name}"));
    let mut out = vec![first];
    out.extend(lines.take_while(|l| l.starts_with(' ')));
    out
}

/// A default button's frame moving with the focus (BM_SETSTYLE) is the
/// dialog focus's own affair, not the mnemonic's: left out of both.
fn without_styles(line: &str) -> String {
    line.split(' ').filter(|word| !word.ends_with(":setstyle")).collect::<Vec<_>>().join(" ")
}

#[test]
fn alt_and_a_letter_do_what_windows_measured() {
    let cases = cases();
    assert_eq!(cases.len(), ORACLE.lines().filter(|l| l.starts_with("case ")).count());
    for x64 in [false, true] {
        for case in cases.iter().filter(|c| !NOT_FOLLOWED.contains(&c.name)) {
            let mut wizard = Wizard::new(case, x64);
            let want = measured(case.name);
            let got = [format!("case {} made focus={} active=1", case.name, wizard.focus_id()), wizard.press(1, case.key), wizard.press(2, case.key)];
            let want: Vec<String> = want.iter().map(|l| without_styles(l)).collect();
            let got: Vec<String> = got.iter().map(|l| without_styles(l)).collect();
            assert_eq!(got, want, "{} x64 {x64}", case.name);
        }
    }
}

/// #2880: Notepad++'s installer. The click on "Next" runs the next,
/// custom, page's message loop before it returns; Alt+I there presses
/// "Install", the same button, though BM_CLICK would do nothing.
#[test]
fn a_mnemonic_presses_the_button_whose_click_is_still_going_on() {
    for x64 in [false, true] {
        let mut wizard = Wizard::new(&case("alone", &[]), x64);
        wizard.nested = true;
        wizard.user32("SendMessageW", &[u64::from(BASE + 1), u64::from(BM_CLICK), 0, 0]);
        assert_eq!(wizard.clicks, 2, "x64 {x64}: {}", wizard.line);
    }
}
