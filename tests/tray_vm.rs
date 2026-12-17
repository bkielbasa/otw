//! Taskbar notification-area icons: the hand-built TRAYTEST.EXE (see
//! scripts/build-tray-pe.py) adds an icon with `Shell_NotifyIconA`, changes
//! its tip on a double-click and removes it on a right-click; TRAYW.EXE
//! and TRAYW32.EXE (scripts/guests/tray.c) use `Shell_NotifyIconW` with
//! version 4, a balloon, and lose their icon with their window (#556).

#[path = "common/drive.rs"]
mod drive;

use std::{cell::RefCell, rc::Rc};

use otw_vm::{kernel::pe::PeImage, session::Session, vm::Vm, win32::SharedState};

const TRAYTEST_EXE: &[u8] = include_bytes!("../binaries/guests/TRAYTEST.EXE");
const TRAYW_EXE: &[u8] = include_bytes!("../binaries/guests/TRAYW.EXE");
const TRAYW32_EXE: &[u8] = include_bytes!("../binaries/guests/TRAYW32.EXE");

fn settle(session: &Session) {
    for _ in 0..8 {
        session.run_programs();
    }
}

#[test]
fn a_program_adds_changes_and_removes_a_tray_icon() {
    drive::own("tray");
    let session = Session::new();
    let load = |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(TRAYTEST_EXE.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(
            vec![("TRAYTEST.EXE".into(), image)],
            shared,
            "TRAYTEST.EXE".into(),
        )
        .map_err(|e| e.to_string())
    };
    let pid = session.spawn("TRAYTEST.EXE", (1024, 700), load).unwrap();
    settle(&session);
    let program = session.program(pid).expect("the program is running");
    {
        let shared = program.shared.borrow();
        assert_eq!(shared.gui.tray.len(), 1);
        let icon = &shared.gui.tray[0];
        assert_eq!(
            (icon.id, icon.callback, icon.tip.as_str()),
            (1, 0x401, "OTW tray test")
        );
        // LoadIconA(NULL, IDI_APPLICATION) has a real image.
        let image = shared.gui.small_icon(icon.icon).expect("icon image");
        assert_eq!((image.width, image.height), (16, 16));
    }

    // A double-click reaches the program as its callback message.
    program.shared.borrow_mut().gui.tray_event(0, 0x203);
    settle(&session);
    assert_eq!(program.shared.borrow().gui.tray[0].tip, "Clicked");

    // A right-click removes the icon and ends the program.
    program.shared.borrow_mut().gui.tray_event(0, 0x205);
    settle(&session);
    assert!(program.shared.borrow().gui.tray.is_empty());
    let exits = session.take_exits();
    assert_eq!(exits.len(), 1);
    assert_eq!(exits[0].result.as_ref().map(|r| r.exit_code), Ok(0));
}

#[test]
fn a_version_4_program_gets_nin_select_and_its_icon_goes_with_its_window() {
    use otw_vm::win32::notifyicon::{TrayInput, NIF_SHOWTIP};
    use otw_vm::win32::GuestMessage;
    drive::own("trayw");
    for (name, bytes) in [("TRAYW.EXE", TRAYW_EXE), ("TRAYW32.EXE", TRAYW32_EXE)] {
        let session = Session::new();
        let load = move |shared: Rc<RefCell<SharedState>>| {
            let image = PeImage::parse(bytes.to_vec()).map_err(|e| e.to_string())?;
            Vm::with_modules_shared(vec![(name.into(), image)], shared, name.into()).map_err(|e| e.to_string())
        };
        let pid = session.spawn(name, (1024, 700), load).unwrap();
        settle(&session);
        let program = session.program(pid).expect("the program is running");
        let hwnd = {
            let mut shared = program.shared.borrow_mut();
            assert_eq!(shared.gui.tray.len(), 1, "{name}");
            let icon = shared.gui.tray[0].clone();
            // NOTIFYICONDATAW read whole: the tip, version 4 (NIM_SETVERSION)
            // with the shell's tip (NIF_SHOWTIP), a real image.
            assert_eq!((icon.id, icon.callback, icon.tip.as_str(), icon.version), (1, 0x8001, "OTW tray test", 4), "{name}");
            assert!(icon.show_tip && icon.shell_tip(), "{name}: NIF_SHOWTIP ({NIF_SHOWTIP:#x})");
            assert!(shared.gui.small_icon(icon.icon).is_some(), "{name}: IDI_INFORMATION's image");
            // Its balloon, for the desktop.
            let balloons = shared.gui.take_tray_requests().balloons;
            assert_eq!(balloons.len(), 1, "{name}");
            assert_eq!((balloons[0].title.as_str(), balloons[0].text.as_str()), ("TRAYW", "The icon is in the notification area"));
            icon.hwnd
        };
        // A left click: WM_LBUTTONUP and NIN_SELECT, packed as version 4
        // has them; the program counts it in its tip.
        assert!(program.shared.borrow_mut().gui.tray_input(hwnd, 1, TrayInput::Mouse(0x202), (900, 740)));
        settle(&session);
        assert_eq!(program.shared.borrow().gui.tray[0].tip, "Clicked 1 time", "{name}");
        // Enter on it after Win+B: NIN_KEYSELECT.
        assert!(program.shared.borrow_mut().gui.tray_input(hwnd, 1, TrayInput::KeySelect, (908, 748)));
        settle(&session);
        assert_eq!(program.shared.borrow().gui.tray[0].tip, "Clicked 2 times", "{name}");
        // Its window closed (the program never says NIM_DELETE): the icon
        // goes with the window, and the program ends.
        program.shared.borrow_mut().gui.enqueue(GuestMessage { hwnd, message: 0x0010, wparam: 0, lparam: 0 });
        settle(&session);
        assert!(program.shared.borrow().gui.tray.is_empty(), "{name}");
        let exits = session.take_exits();
        assert_eq!(exits.len(), 1, "{name}");
    }
}

/// A burst of balloons (#499): TRAYW.EXE burst adds four more icons, each
/// with its balloon at once; through the desktop's bridge they become
/// notices, three cards stacked and the rest waiting, at the scale the
/// program set (dpi144: 150 %).
#[test]
fn a_burst_of_balloons_stacks_three_cards_at_the_users_scale() {
    use otw_vm::shell::{banner, panel, tray_bridge::Bridge, Shell};
    drive::own("trayw-burst");
    let session = Session::new();
    let load = |shared: Rc<RefCell<SharedState>>| {
        let image = PeImage::parse(TRAYW_EXE.to_vec()).map_err(|e| e.to_string())?;
        Vm::with_modules_shared(vec![("TRAYW.EXE".into(), image)], shared, "TRAYW.EXE dpi144 burst".into()).map_err(|e| e.to_string())
    };
    let pid = session.spawn("TRAYW.EXE", (1024, 700), load).unwrap();
    settle(&session);
    let program = session.program(pid).expect("the program is running");
    let mut shell = Shell::new(None, Vec::new());
    shell.set_screen(1024, 700);
    let mut bridge = Bridge::default();
    bridge.begin(vec![(1, 0)]);
    bridge.add(1, "TRAYW.EXE", &mut program.shared.borrow_mut().gui, pid, "C:\\TRAYW.EXE");
    bridge.finish(&mut shell);
    assert_eq!(shell.program_icon_rects().len(), 5, "five icons");
    shell.tick_notices_now();
    let titles: Vec<String> = shell.notices().banners.iter().map(|b| b.notice.lines().0.to_owned()).collect();
    assert_eq!(titles, ["TRAYW", "Burst 1 of 4", "Burst 2 of 4"]);
    assert_eq!(shell.notices().waiting.len(), 2);
    assert_eq!(shell.notices().banners[0].notice.app.name, "TRAYW");
    // The program set the scale: the cards are 150 % wide.
    let id = shell.notices().banners[2].notice.id;
    assert_eq!(shell.banner_rect(id).unwrap().width(), panel::Scale(150).px(banner::WIDTH));
    // Each icon's program hears its balloon showed.
    let shown = bridge.take(&mut shell).into_iter().filter(|d| d.input == otw_vm::win32::notifyicon::TrayInput::BalloonShow).count();
    assert_eq!(shown, 3);
}

/// The bare-metal kernel's heap refuses a block too large to give, where
/// Linux would promise it: the runner here does too (#348).
#[global_allocator]
static HEAP: otw_vm::kernel::sized::TestHeap = otw_vm::kernel::sized::TestHeap;
