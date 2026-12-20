//! Tests of finding windows, the foreground and display changes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::message_tests::{PBM_GETPOS, PROGRESS_PROC, Sparse, two_processes, with_progress_bar};
use super::screen_tests::{another_process, end_process, process_with_window};

#[test]
fn find_window_finds_another_processs_top_level_window_by_its_class() {
    // Issue #120: a second firefox.exe looks for the running one's
    // remote window, a hidden WS_CAPTION top-level window of a class
    // named after the program and profile, with no title
    // (FindWindowW(class, NULL)), and sends it its command line in a
    // WM_COPYDATA. FindWindow looked only at the caller's own
    // windows: it found none, and Firefox said the running one was
    // not responding.
    let class = "Firefox_Test01_RemoteWindow";
    let (firefox, hwnd) = process_with_window(class, WS_CAPTION, 0, "");
    let firefox_pid = firefox.shared.borrow().pid;
    let second = another_process();
    assert_eq!(find_any_window(&second, 0, 0, Some(class), None), hwnd);
    assert_eq!(find_any_window(&second, 0, 0, Some(&class.to_ascii_lowercase()), None), hwnd, "class names are not case-sensitive");
    assert_eq!(find_any_window(&second, 0, 0, Some(class), Some("")), hwnd, "with its (empty) title");
    assert_eq!(find_any_window(&second, 0, 0, Some(class), Some("Mozilla Firefox")), 0, "the title must match too");
    assert_eq!(find_any_window(&second, 0, 0, Some("Firefox_Other_RemoteWindow"), None), 0, "another profile's");
    // It is that process's window: a message to it goes there.
    assert_eq!(crate::win32::xmsg::other_process(&second, hwnd), Some(firefox_pid));
    // FindWindowEx: not among another window's children, and none
    // after it.
    assert_eq!(find_any_window(&second, hwnd, 0, Some(class), None), 0);
    assert_eq!(find_any_window(&second, 0, hwnd, Some(class), None), 0);
    // Gone with its process.
    end_process(&firefox);
    assert_eq!(find_any_window(&second, 0, 0, Some(class), None), 0);
    end_process(&second);
}

#[test]
fn set_foreground_window_follows_the_foreground_rules_and_flashes_when_refused() {
    // Issue #138: SetForegroundWindow was SetActiveWindow, and
    // GetForegroundWindow the caller's own active window.
    let (front, front_hwnd) = process_with_window("OTW_Front_138", WS_POPUP | WS_VISIBLE, 0, "Front");
    let front_pid = front.shared.borrow().pid;
    // The user chose it: no other process may take the foreground on
    // its own while it runs.
    crate::win32::foreground::set_by_user(front_pid, front_hwnd);
    let (back, back_hwnd) = process_with_window("OTW_Back_138", WS_POPUP | WS_VISIBLE, 0, "Back");
    let back_pid = back.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(back_pid));
    let foreground = || crate::win32::kobj::with(|k| k.foreground_window());
    // Shown in the background: its button flashes.
    assert!(back.shared.borrow().gui.flashing.contains(&back_hwnd));
    back.shared.borrow_mut().gui.flashing.clear();
    back.shared.borrow_mut().gui.active_hwnd = 0;
    // Refused: FALSE, not activated, the button flashes; the
    // foreground window is the other process's, whoever asks.
    assert!(!set_foreground_window(&back, &mut memory, back_hwnd));
    assert_eq!(back.shared.borrow().gui.active_hwnd, 0, "not activated");
    assert_eq!(back.shared.borrow().gui.flashing, [back_hwnd]);
    assert_eq!(foreground(), front_hwnd);
    // The foreground process lets it (AllowSetForegroundWindow): it
    // takes the foreground, and stops flashing.
    assert!(crate::win32::kobj::with(|k| k.allow_foreground(front_pid, back_pid)));
    assert!(set_foreground_window(&back, &mut memory, back_hwnd));
    assert_eq!(foreground(), back_hwnd);
    assert_eq!(back.shared.borrow().gui.active_hwnd, back_hwnd);
    assert!(back.shared.borrow().gui.flashing.is_empty());
    // Now the foreground process, it hands it to the other process's
    // window: that process's thread activates it.
    assert!(set_foreground_window(&back, &mut memory, front_hwnd));
    assert_eq!(foreground(), front_hwnd);
    assert!(crate::win32::xmsg::take(&front));
    assert_eq!(front.shared.borrow().gui.pending_activate, Some(front_hwnd));
    // It gave the foreground away: in the background again, it may
    // not take it back.
    assert!(!set_foreground_window(&back, &mut memory, back_hwnd));
    assert_eq!(foreground(), front_hwnd);
    // Not a window: FALSE.
    assert!(!set_foreground_window(&back, &mut memory, 0x1234_5678));
    end_process(&back);
    end_process(&front);
}

#[test]
fn a_window_of_another_process_flashes_when_its_set_foreground_window_is_refused() {
    let (owner, hwnd) = process_with_window("OTW_Flash_138", WS_POPUP, 0, "Flash");
    let pid = owner.shared.borrow().pid;
    let asker = another_process();
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(asker.shared.borrow().pid));
    crate::win32::xmsg::activate_in(&asker, &mut memory, pid, hwnd, false);
    assert!(crate::win32::xmsg::take(&owner));
    assert_eq!(owner.shared.borrow().gui.flashing, [hwnd]);
    assert_eq!(owner.shared.borrow().gui.pending_activate, None);
    crate::win32::xmsg::activate_in(&asker, &mut memory, pid, hwnd, true);
    assert!(crate::win32::xmsg::take(&owner));
    assert_eq!(owner.shared.borrow().gui.pending_activate, Some(hwnd));
    end_process(&owner);
    end_process(&asker);
}

#[test]
fn flash_window_lights_the_taskbar_button_until_stopped_or_activated() {
    let (ctx, hwnd) = process_with_window("OTW_FlashWindow_138", WS_POPUP, 0, "Flash");
    ctx.shared.borrow_mut().gui.active_hwnd = 0;
    assert_eq!(flash_window(&ctx, hwnd, true), 0, "was not active");
    assert_eq!(ctx.shared.borrow().gui.flashing, [hwnd]);
    assert_eq!(flash_window(&ctx, hwnd, false), 0);
    assert!(ctx.shared.borrow().gui.flashing.is_empty(), "FLASHW_STOP");
    flash_window(&ctx, hwnd, true);
    // The window in use does not flash.
    ctx.shared.borrow_mut().gui.active_hwnd = hwnd;
    assert_eq!(flash_window(&ctx, hwnd, true), 1);
    assert!(ctx.shared.borrow().gui.flashing.is_empty());
    end_process(&ctx);
}

#[test]
fn find_window_prefers_the_callers_own_window_and_forgets_destroyed_ones() {
    let class = "OTW_Shared_Class_120";
    let (first, theirs) = process_with_window(class, WS_POPUP, 0, "Theirs");
    let (mine_ctx, mine) = process_with_window(class, WS_POPUP, 0, "Mine");
    assert_eq!(find_any_window(&mine_ctx, 0, 0, Some(class), None), mine, "its own window first");
    assert_eq!(find_any_window(&mine_ctx, 0, mine, Some(class), None), theirs, "then the other process's");
    assert_eq!(find_any_window(&first, 0, 0, Some(class), Some("Mine")), mine);
    destroy_window_record(&mine_ctx, mine);
    assert_eq!(find_any_window(&first, 0, 0, Some(class), Some("Mine")), 0, "destroyed");
    end_process(&first);
    end_process(&mine_ctx);
}

#[test]
fn find_window_passes_over_message_only_windows_and_findwindowex_hwnd_message_finds_them() {
    let class = "OTW_MessageOnly_120";
    let (owner, hwnd) = process_with_window(class, 0, HWND_MESSAGE, "");
    let asker = another_process();
    assert_eq!(find_any_window(&asker, 0, 0, Some(class), None), 0, "FindWindow does not see message-only windows");
    assert_eq!(find_any_window(&asker, HWND_MESSAGE, 0, Some(class), None), hwnd);
    end_process(&owner);
    end_process(&asker);
}

#[test]
fn another_process_finds_a_window_by_the_title_it_was_given_later() {
    let class = "OTW_Retitled_120";
    let (owner, hwnd) = process_with_window(class, WS_POPUP, 0, "Before #120");
    let asker = another_process();
    assert_eq!(find_any_window(&asker, 0, 0, None, Some("Before #120")), hwnd);
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(owner.shared.borrow().pid));
    memory.write_bytes(0x5000, b"After #120\0").unwrap();
    def_window_proc(&owner, &mut memory, hwnd, WM_SETTEXT, 0, 0x5000);
    assert_eq!(owner.shared.borrow().gui.window(hwnd).map(|w| w.title.clone()), Some("After #120".into()));
    assert_eq!(find_any_window(&asker, 0, 0, None, Some("Before #120")), 0);
    assert_eq!(find_any_window(&asker, 0, 0, None, Some("After #120")), hwnd);
    end_process(&owner);
    end_process(&asker);
}

#[test]
fn a_message_posted_from_another_process_lands_in_the_queue() {
    use crate::win32::xmsg::{self, Kind};
    let (receiver, sender, hwnd) = two_processes();
    let owner = receiver.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), 1);
    xmsg::post(&sender, &mut memory, Some(owner), Kind::Posted, false, [hwnd, 0x8005, 1, 2]).unwrap();
    assert!(xmsg::take(&receiver));
    let shared = receiver.shared.borrow();
    assert_eq!(shared.gui.posted.back().map(|m| (m.hwnd, m.message, m.wparam, m.lparam)), Some((hwnd, 0x8005, 1, 2)));
    // A pointer cannot be posted to another process.
    drop(shared);
    assert_eq!(xmsg::post(&sender, &mut memory, Some(owner), Kind::Posted, false, [hwnd, xmsg::WM_COPYDATA, 0, 0x1000]), Err(xmsg::ERROR_MESSAGE_SYNC_ONLY));
    // One that arrives after its window was destroyed goes with the
    // window (#445): no thread of the receiver gets it.
    receiver.shared.borrow_mut().gui.posted.clear();
    xmsg::post(&sender, &mut memory, Some(owner), Kind::Posted, false, [hwnd, 0x8006, 1, 2]).unwrap();
    receiver.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != hwnd);
    xmsg::take(&receiver);
    assert!(receiver.shared.borrow().gui.posted.is_empty());
}

#[test]
fn nothing_is_sent_to_a_process_that_ended() {
    use crate::win32::xmsg::{self, Sent};
    let (receiver, sender, hwnd) = two_processes();
    let owner = receiver.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.end(owner, 0));
    let mut memory = Sparse(Default::default(), 1);
    assert_eq!(xmsg::send(&sender, &mut memory, owner, false, [hwnd, PBM_GETPOS, 0, 0], None), Sent::NoWindow);
    assert_eq!(window_owner(&sender, hwnd), (0, 0), "IsWindow is false");
}

#[test]
fn a_screen_change_refits_maximized_windows_thread_by_thread() {
    let ctx = with_progress_bar(0x300, 2);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.windows[0].maximized = true;
        let other = GuestWindow { hwnd: 0x400, thread: 3, class: "msctls_progress32".into(), wndproc: PROGRESS_PROC, width: 50, height: 16, extra: vec![0; 16], ..Default::default() };
        let child = GuestWindow { hwnd: 0x500, thread: 2, parent: 0x300, style: WS_CHILD, class: "msctls_progress32".into(), wndproc: PROGRESS_PROC, extra: vec![0; 16], ..Default::default() };
        shared.gui.windows.push(other);
        shared.gui.windows.push(child);
        screen_changed(&mut shared.gui, 1280, 1024);
        assert_eq!(shared.gui.screen, (1280, 1024));
        // Top-level windows only are told.
        assert_eq!(shared.gui.display_pending, vec![0x300, 0x400]);
        // The same size again changes nothing.
        shared.gui.display_pending.clear();
        screen_changed(&mut shared.gui, 1280, 1024);
        assert!(shared.gui.display_pending.is_empty());
        screen_changed(&mut shared.gui, 1024, 768);
        screen_changed(&mut shared.gui, 1280, 1024);
    }
    // Thread 2 hears of it for its own window: maximized, it fills the
    // new work area; thread 3's waits for thread 3.
    let mut memory = Sparse(Default::default(), 2);
    display_changed(&ctx, &mut memory);
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(0x300).unwrap();
    let frame = frame_width(window.style, 0);
    assert_eq!((window.x, window.y, window.width, window.height), (-frame, -frame, 1280 + 2 * frame, 1024 - TASKBAR_HEIGHT + 2 * frame));
    assert_eq!(shared.gui.display_pending, vec![0x400]);
    assert_eq!(shared.gui.window(0x400).unwrap().width, 50, "not maximized: left as it is");
}

#[test]
fn thirty_two_bit_programs_reach_the_display_modes() {
    use crate::kernel::pe::ImportName;
    use crate::win32::adapter::{tests::install_memory, Mode, Takes};
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    install_memory(Takes::Now, Mode::new(1024, 768));
    let mut memory = Sparse(Default::default(), 1);
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, memory, &ImportName::ByName(name.into()), args, 0).map(|o| o.value);
    // DEVMODEA: dmSize at 36, the fields at 40, the size at 108 and 112.
    memory.write_bytes(0x1000 + 36, &156u16.to_le_bytes());
    assert_eq!(call(&mut memory, "EnumDisplaySettingsA", &[0, 2, 0x1000]), Some(1));
    assert_eq!(memory.read_bytes(0x1000 + 108, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())), Some(1280));
    assert_eq!(call(&mut memory, "EnumDisplaySettingsA", &[0, 3, 0x1000]), Some(0));
    memory.write_u32(0x1000 + 40, 0x18_0000);
    memory.write_u32(0x1000 + 108, 800);
    memory.write_u32(0x1000 + 112, 600);
    assert_eq!(call(&mut memory, "ChangeDisplaySettingsA", &[0x1000, 0]), Some(0));
    assert_eq!(ctx.shared.borrow().gui.screen, (800, 600));
    assert_eq!(call(&mut memory, "GetSystemMetrics", &[0]), Some(800));
}
