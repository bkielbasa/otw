//! The Menu over a file job's progress window (#2331): it was painted
//! under the window and got no keys (Esc cancelled the job, the rest was
//! swallowed). The Menu is in front and has the keys and the presses; the
//! job goes on under it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A compression shown and not finishing by itself.
fn compressing(name: &str) -> Fixture {
    let mut f = fixture(name);
    let noise: Vec<u8> = (0..2_000_000u32).map(|i| (i.wrapping_mul(1_664_525) >> 24) as u8).collect();
    std::fs::write(disk(&f, "My Documents/big.bin"), &noise).unwrap();
    f.shell.job_first_slice = Duration::ZERO;
    f.shell.job_slice = Duration::ZERO;
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "big.bin");
    f.shell.execute(Command::CompressZip, Place::Explorer);
    assert!(f.shell.job_shown());
    f
}

#[test]
fn the_menu_over_a_progress_window_has_the_keys_and_esc_closes_it() {
    let mut f = compressing("job-under-keys");
    assert!(f.shell.key(Key::Logo, Mods::default()));
    assert!(f.shell.grid_open());
    type_text(&mut f.shell, "note");
    assert_eq!(f.shell.search_text(), Some("note"));
    // Esc is the Menu's: it closes it, not the job.
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.grid_open());
    assert!(f.shell.job_shown(), "the job goes on");
    // In front again: Esc cancels it.
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.job_shown());
    assert!(!disk(&f, "My Documents/big.zip").exists());
}

#[test]
fn enter_in_the_menu_starts_what_it_found_and_the_job_goes_on() {
    let mut f = compressing("job-under-enter");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "note");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(!f.shell.grid_open() && f.shell.job_shown());
}

#[test]
fn the_menu_is_painted_over_the_progress_window_and_takes_the_presses_in_it() {
    let mut f = compressing("job-under-press");
    let job = f.shell.job_rect();
    let job_alone = paint_top(&f.shell);
    press(&mut f.shell, Key::Logo);
    let menu = f.shell.grid.as_ref().unwrap().layout.rect;
    let both = paint_top(&f.shell);
    // The same Menu with no job under it.
    let held = f.shell.job.take();
    let menu_alone = paint_top(&f.shell);
    f.shell.job = held;
    let (mut shared, mut told_apart) = (0, 0);
    for y in (job.top.max(menu.top + 8)..job.bottom.min(menu.bottom - 8)).step_by(3) {
        for x in (job.left.max(menu.left + 8)..job.right.min(menu.right - 8)).step_by(3) {
            assert_eq!(both.get(x, y), menu_alone.get(x, y), "the Menu at ({x},{y})");
            shared += 1;
            told_apart += u32::from(menu_alone.get(x, y) != job_alone.get(x, y));
        }
    }
    assert!(shared > 100 && told_apart > 20, "{shared} {told_apart}");
    // A press in the Menu is its own.
    click_item(&mut f.shell, "All programs");
    click_item(&mut f.shell, "Notepad");
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(f.shell.job_shown());
}

#[test]
fn a_press_outside_the_menu_closes_it_and_is_the_progress_windows() {
    let mut f = compressing("job-under-cancel");
    press(&mut f.shell, Key::Logo);
    let menu = f.shell.grid.as_ref().unwrap().layout.rect;
    let cancel = center(f.shell.job_cancel_rect().unwrap());
    // (Where the Menu covers Cancel, a press elsewhere only closes it.)
    let outside = if menu.contains(cancel.0, cancel.1) { (menu.right + 4, menu.top) } else { cancel };
    click(&mut f.shell, outside);
    assert!(!f.shell.grid_open());
    if outside != cancel {
        assert!(f.shell.job_shown());
        click(&mut f.shell, cancel);
    }
    assert!(!f.shell.job_shown());
}
