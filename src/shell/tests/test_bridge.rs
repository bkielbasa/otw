//! The kernel's test bridge in the shell (#1787): its icon and tip while
//! it is on, and the programs it asks for, started as Run starts them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn the_bridge_shows_in_the_notification_area_while_it_is_on() {
    let mut f = fixture("bridge-tray");
    assert!(f.shell.bridge_icon_rect().is_none(), "off: no icon");
    let before = f.shell.tray_rect();
    f.shell.set_test_bridge(true);
    let icon = f.shell.bridge_icon_rect().expect("on: its icon shows");
    assert_eq!(f.shell.tray_rect().width(), before.width() + TRAY_SLOT);
    assert!(f.shell.tray_rect().contains(icon.left, icon.top));
    // It does not sit on any other icon.
    for (other, rect) in f.shell.tray_icons() {
        if other != tray::TrayIcon::Bridge {
            assert!(rect.intersect(&icon).is_empty(),"{other:?} at {rect:?} is under it");
        }
    }
    assert_eq!(f.shell.tray_icon_rect_of(tray::TrayIcon::Bridge), Some(icon));
    f.shell.pointer_move(icon.left + 8, icon.top + 8);
    assert_eq!(f.shell.hover_target(), Some(crate::shell::test_bridge::TRAY_HOVER));
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Bridge), "Test bridge is on: this computer can be controlled from the local network");
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    f.shell.set_test_bridge(false);
    assert!(f.shell.bridge_icon_rect().is_none());
    assert_eq!(f.shell.tray_rect().width(), before.width());
}

#[test]
fn the_bridge_runs_a_program_only_for_someone_logged_on_and_as_run_does() {
    let mut f = fixture("bridge-run");
    // Nobody logged on: nothing runs.
    assert!(f.shell.run_from_bridge("notepad C:\\README.TXT").is_err());
    assert!(f.shell.take_launch().is_none());
    with_accounts(&mut f);
    // At the logon screen: still nothing.
    assert!(f.shell.run_from_bridge("notepad").is_err());
    create_first(&mut f, "Alice", "secret");
    f.shell.run_from_bridge("notepad C:\\README.TXT").unwrap();
    let launch = f.shell.take_launch().expect("Notepad starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\WINDOWS\\NOTEPAD.EXE", "C:\\README.TXT"));
    assert!(launch.token.is_none(), "as the logged-on user, unelevated");
    // A program that needs an administrator asks at the machine first.
    admin_program(&f, "SETUP/INSTALL.EXE");
    f.shell.run_from_bridge("C:\\SETUP\\INSTALL.EXE").unwrap();
    assert!(f.shell.take_launch().is_none(), "not before she agrees at the machine");
    assert!(f.shell.elevation_shown().is_some());
    end_accounts();
}
