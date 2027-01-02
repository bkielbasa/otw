//! The shell's side of the Open with picker: showing it, its clicks, its
//! painting, and what OK starts.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{Chosen, Focus, Picker, APP_CENTER};
use crate::shell::*;

impl Shell {
    /// The picker for `target` (a file's guest path, or a link), with the
    /// programs that are on the drive.
    pub(in crate::shell) fn picker_for(&self, target: &str, admin: bool, exec: bool) -> Picker {
        Picker::new(&self.user_hkcu(), target, admin, exec, &|program| self.program_on_drive(program).is_some())
    }

    /// Ask which program opens `target`; with `exec` the one chosen opens
    /// it.
    pub(in crate::shell) fn ask_open_with(&mut self, target: &str, admin: bool, exec: bool) {
        let picker = self.picker_for(target, admin, exec);
        let text = picker.text();
        self.commit_rename();
        self.menu = None;
        self.dialog = Some(self.make_dialog("Open with", &text, DialogKind::OpenWith(picker)));
    }

    /// The same for `OpenWith.exe`, which waits for the answer (#2463): the
    /// picker holds its `asker` until it closes, whatever closes it.
    pub(in crate::shell) fn ask_open_with_for(&mut self, target: &str, asker: crate::win32::explorer::Asker) {
        self.ask_open_with(target, false, true);
        if let Some(Dialog { kind: DialogKind::OpenWith(picker), .. }) = &mut self.dialog {
            picker.asker = Some(asker);
        }
    }

    /// "Open with..." on a file of the folder window or the desktop.
    pub(in crate::shell) fn ask_open_with_path(&mut self, path: &[String]) {
        let Some(guest) = self.volume.as_ref().map(|volume| volume.guest_path(path)) else { return };
        self.ask_open_with(&guest, false, true);
    }

    /// The picker's OK: the program chosen opens the file or link (and
    /// with "Always", is the kind's default from now on).
    pub(in crate::shell) fn open_with_chosen(&mut self, picker: &Picker) {
        let chosen = picker.choose(&self.user_hkcu());
        if let Some(asker) = picker.asker.as_ref().filter(|_| chosen != Chosen::Nothing) {
            asker.chosen();
        }
        // Default apps shows the change.
        if self.settings.as_ref().is_some_and(|window| window.section == settings::Section::Apps) {
            self.show_apps();
        }
        match chosen {
            Chosen::Nothing | Chosen::Kept => {}
            Chosen::Viewer => {
                let Some(volume) = self.volume.clone() else { return };
                self.open_picture(volume.canonical(&volume::from_guest(&picker.target)));
            }
            Chosen::Start { program, arguments } => match self.program_on_drive(&program) {
                Some(path) => self.start_program_maybe_elevated(path, arguments, picker.admin),
                None => self.message(&picker.target, &format!("Cannot find the program '{program}'.")),
            },
        }
    }

    /// The App Center, where programs are installed from.
    pub(in crate::shell) fn open_app_center(&mut self) {
        let program = join(&parse_path(updates::APP_CENTER_DIR), "app-center-gui.exe");
        self.start_program(program, String::new());
    }

    /// A press in the picker: a program (a double click on it: OK), the
    /// App Center line, the check box. Whether it was the picker's.
    pub(in crate::shell) fn open_with_press(&mut self, x: i32, y: i32) -> bool {
        let Some(dialog) = &self.dialog else { return false };
        let DialogKind::OpenWith(picker) = &dialog.kind else { return false };
        let (left, top, right) = Self::chooser_area(dialog);
        let row = picker.rows(left, top, right).into_iter().find(|(_, rect)| rect.contains(x, y)).map(|(index, _)| index);
        let link = picker.link_rect(left, top, right).contains(x, y);
        let tick = picker.shows_always() && picker.always_rect(left, top, right).contains(x, y);
        if let Some(index) = row {
            let double = self.double_click(ClickTarget::Chooser(index));
            if let Some(Dialog { kind: DialogKind::OpenWith(picker), .. }) = &mut self.dialog {
                picker.selected = index;
                picker.focus = Focus::List;
            }
            if double {
                self.dialog_choice(DialogButton::Ok);
            }
        } else if link {
            self.dialog = None;
            self.open_app_center();
            self.dialog_closed();
        } else if tick {
            if let Some(Dialog { kind: DialogKind::OpenWith(picker), .. }) = &mut self.dialog {
                picker.always = !picker.always;
                picker.focus = Focus::Always;
            }
        }
        row.is_some() || link || tick
    }

    /// The wheel over the picker: its list moves.
    pub(in crate::shell) fn open_with_wheel(&mut self, x: i32, y: i32, lines: i32) -> bool {
        match &mut self.dialog {
            Some(Dialog { kind: DialogKind::OpenWith(picker), rect, .. }) if rect.contains(x, y) => {
                picker.wheel(lines);
                true
            }
            _ => false,
        }
    }

    /// The picker's program rows, its App Center line and its check box
    /// on the screen, when it is shown (scripted input and tests).
    pub fn open_with_rects(&self) -> Option<(Vec<Rect>, Rect, Rect)> {
        let dialog = self.dialog.as_ref()?;
        let DialogKind::OpenWith(picker) = &dialog.kind else { return None };
        let (left, top, right) = Self::chooser_area(dialog);
        let rows = picker.rows(left, top, right).into_iter().map(|(_, rect)| dialog.on_screen(rect)).collect();
        Some((rows, dialog.on_screen(picker.link_rect(left, top, right)), dialog.on_screen(picker.always_rect(left, top, right))))
    }

    /// The picker shown, if it is.
    pub fn open_with_picker(&self) -> Option<&Picker> {
        match &self.dialog.as_ref()?.kind {
            DialogKind::OpenWith(picker) => Some(picker),
            _ => None,
        }
    }

    /// The picker's programs (their icons and names, the one chosen
    /// highlighted), its App Center line and its check box.
    pub(in crate::shell) fn paint_open_with(&self, p: &mut Painter<'_>, dialog: &Dialog, picker: &Picker) {
        let (left, top, right) = Self::chooser_area(dialog);
        for (index, row) in picker.rows(left, top, right) {
            let Some(choice) = picker.choices.get(index) else { continue };
            if index == picker.selected {
                if picker.focus == Focus::List {
                    theme::rounded_box(p, row.inflate(0, -2), 4, theme::selection(), theme::accent());
                } else {
                    theme::rounded(p, row.inflate(0, -2), 4, theme::selection());
                }
            }
            let program = choice.program();
            let icon = if program.is_empty() { icons::Picture::Art(Art::Picture) } else { self.icon_for(&parse_path(&program), false, 32, 0).0 };
            icon.draw(p, row.left + 6, row.top + (row.height() - 32) / 2, 32);
            with_clip(p, row.inflate(-2, 0), |p| {
                p.utext(row.left + 48, row.top + (row.height() - 13) / 2, &choice.name, theme::text(), index == picker.selected);
            });
        }
        let link = picker.link_rect(left, top, right);
        if picker.focus == Focus::AppCenter {
            theme::rounded_box(p, link.inflate(2, 0), 4, theme::surface(), theme::accent());
        }
        let y = link.top + (link.height() - 13) / 2;
        p.utext(link.left + 2, y, APP_CENTER, theme::accent(), false);
        p.hline(link.left + 2, link.left + 2 + glyphs::width(APP_CENTER), y + 13, theme::accent());
        if !picker.shows_always() {
            return;
        }
        let check = picker.always_rect(left, top, right);
        if picker.focus == Focus::Always {
            theme::rounded_box(p, check.inflate(3, 0), 4, theme::surface(), theme::accent());
        }
        let tick = Rect::sized(check.left, check.top + (check.height() - 14) / 2, 14, 14);
        if picker.always {
            theme::rounded(p, tick, 3, theme::accent_strong());
            p.utext(tick.left + 3, tick.top, "x", 0xFFFFFF, true);
        } else {
            theme::rounded_box(p, tick, 3, theme::well(), theme::border());
        }
        p.umnemonic(tick.right + 8, check.top + (check.height() - 13) / 2, &picker.always_label(), theme::text());
    }
}
