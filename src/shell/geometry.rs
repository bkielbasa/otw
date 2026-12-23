//! Where things are: the rectangles of icons, windows, the taskbar, the
//! tray and dialogs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    // ── Geometry ─────────────────────────────────────────────────────────

    pub(super) fn rows_per_column(&self) -> usize {
        let s = self.bar_scale();
        ((self.screen.1 - taskbar_height() - s.px(8)) / s.px(CELL_HEIGHT)).max(1) as usize
    }

    /// A desktop icon's cell, at the shell's scale (#1772).
    pub(super) fn icon_cell(&self, index: usize) -> Rect {
        let s = self.bar_scale();
        let rows = self.rows_per_column();
        let (column, row) = ((index / rows) as i32, (index % rows) as i32);
        Rect::sized(
            s.px(4) + column * s.px(CELL_WIDTH),
            s.px(6) + row * s.px(CELL_HEIGHT),
            s.px(CELL_WIDTH),
            s.px(CELL_HEIGHT),
        )
    }

    /// Hit area of a desktop icon: the image and its label.
    pub(super) fn icon_hit(&self, index: usize) -> Rect {
        let s = self.bar_scale();
        let cell = self.icon_cell(index);
        Rect::new(cell.left + s.px(8), cell.top, cell.right - s.px(8), cell.top + s.px(64))
    }

    /// A desktop icon's image: 32 pixels at 100 %, centred at the top of
    /// its cell.
    pub(super) fn icon_image_rect(&self, index: usize) -> Rect {
        let s = self.bar_scale();
        let cell = self.icon_cell(index);
        let size = s.px(32);
        Rect::sized(cell.left + (cell.width() - size) / 2, cell.top + s.px(2), size, size)
    }

    /// The top of a desktop icon's label in its cell, and its line pitch.
    pub(super) fn label_top(&self, cell: Rect) -> (i32, i32) {
        let s = self.bar_scale();
        (cell.top + s.px(38), s.px(13))
    }

    /// A desktop icon's label in at most two lines of its cell's width, in
    /// the face `s.text(13)` (#1772).
    pub(super) fn label_lines(label: &str, s: panel::Scale) -> Vec<String> {
        let size = s.text(13);
        let room = s.px(CELL_WIDTH - 6);
        let fit = |text: &str| glyphs::fit_by(text, room, |t| glyphs::width_sized(t, false, size));
        let mut lines = wrap_sized(label, room, false, size);
        if lines.len() > 2 {
            lines.truncate(2);
            lines[1] = fit(&format!("{}\u{2026}", lines[1]));
        }
        lines.into_iter().map(|line| fit(&line)).collect()
    }

    pub(super) fn caption_rect(e: &Explorer) -> Rect {
        Rect::new(
            e.rect.left + 3,
            e.rect.top + 3,
            e.rect.right - 3,
            e.rect.top + 3 + CAPTION,
        )
    }

    pub(super) fn close_rect(e: &Explorer) -> Rect {
        Rect::sized(
            e.rect.right - 3 - CAPTION_BUTTON,
            e.rect.top + 3,
            CAPTION_BUTTON,
            CAPTION,
        )
    }

    /// Maximize (or restore) and minimize buttons, left of close.
    pub(super) fn max_rect(e: &Explorer) -> Rect {
        Self::close_rect(e).offset(-CAPTION_BUTTON, 0)
    }

    pub(super) fn min_rect(e: &Explorer) -> Rect {
        Self::max_rect(e).offset(-CAPTION_BUTTON, 0)
    }

    /// The caption icon, which opens the window menu.
    pub(super) fn icon_rect(e: &Explorer) -> Rect {
        Rect::sized(e.rect.left + 5, e.rect.top + 4, 16, 16)
    }

    pub(super) fn window_menu_items(&self) -> Vec<Item> {
        let maximized = self.explorer.as_ref().is_some_and(|e| e.restore.is_some());
        vec![
            Item::command("&Restore", Command::Restore).enabled(maximized),
            Item::command("Mi&nimize", Command::Minimize),
            Item::command("Ma&ximize", Command::Maximize).enabled(!maximized),
            Item::separator(),
            Item::command("&Close", Command::Close)
                .accel("Alt+F4")
                .default_item(),
        ]
    }

    pub(super) fn bar_rects(&self) -> Vec<Rect> {
        let Some(e) = &self.explorer else {
            return Vec::new();
        };
        let top = e.rect.top + 3 + CAPTION;
        let mut x = e.rect.left + 3;
        BAR_MENUS
            .iter()
            .map(|label| {
                let width = glyphs::mnemonic_width(label) + 12;
                let rect = Rect::new(x, top + 1, x + width, top + MENU_BAR - 1);
                x += width;
                rect
            })
            .collect()
    }

    pub(super) fn up_rect(e: &Explorer) -> Rect {
        Rect::sized(
            e.rect.left + 8,
            e.rect.top + 3 + CAPTION + MENU_BAR + 3,
            24,
            22,
        )
    }

    pub(super) fn address_rect(e: &Explorer) -> Rect {
        let top = e.rect.top + 3 + CAPTION + MENU_BAR + 4;
        Rect::new(e.rect.left + 94, top, e.rect.right - 10, top + 20)
    }

    pub(super) fn list_rect(e: &Explorer) -> Rect {
        Rect::new(
            e.rect.left + 3,
            e.rect.top + 3 + CAPTION + MENU_BAR + TOOLBAR,
            e.rect.right - 3,
            e.rect.bottom - 3 - STATUS_BAR - 2,
        )
    }

    pub(super) fn visible_rows(&self, e: &Explorer) -> usize {
        (self.rows_rect_unclipped(e).height() / ROW_HEIGHT).max(1) as usize
    }

    pub(super) fn rows_rect_unclipped(&self, e: &Explorer) -> Rect {
        let inner = Self::list_rect(e).inflate(-2, -2);
        Rect::new(
            inner.left,
            inner.top + ROW_HEIGHT,
            inner.right,
            inner.bottom,
        )
    }

    pub(super) fn overflows(&self, e: &Explorer) -> bool {
        e.entries.len() > self.visible_rows(e)
    }

    pub(super) fn rows_rect(&self, e: &Explorer) -> Rect {
        let rows = self.rows_rect_unclipped(e);
        if self.overflows(e) {
            Rect::new(
                rows.left,
                rows.top,
                rows.right - user::SCROLL_SIZE,
                rows.bottom,
            )
        } else {
            rows
        }
    }

    pub(super) fn scroll_rect(&self, e: &Explorer) -> Rect {
        let rows = self.rows_rect_unclipped(e);
        let inner = Self::list_rect(e).inflate(-2, -2);
        Rect::new(
            rows.right - user::SCROLL_SIZE,
            inner.top,
            rows.right,
            rows.bottom,
        )
    }

    pub(super) fn name_width(&self, e: &Explorer) -> i32 {
        (self.rows_rect(e).width() - 190).max(100)
    }

    pub(super) fn ensure_visible(&mut self) {
        let Some(e) = &self.explorer else {
            return;
        };
        let visible = self.visible_rows(e);
        let Some(explorer) = self.explorer.as_mut() else {
            return;
        };
        if let Some(selected) = explorer.selected {
            if selected < explorer.scroll {
                explorer.scroll = selected;
            } else if selected >= explorer.scroll + visible {
                explorer.scroll = selected + 1 - visible;
            }
        }
    }

    /// The notification area: icons, then the clock (date and time), at
    /// the right.
    /// Slots before the programs' icons: OTW's own update icon, then the
    /// network's (on a computer with a network card).
    pub(super) fn own_tray_icons(&self) -> i32 {
        i32::from(self.updates.attention().is_some() && self.login.is_none())
            + i32::from(self.network_icon().is_some())
            + i32::from(self.bluetooth_icon())
            + i32::from(self.speaker_icon())
            + i32::from(self.microphone_icon())
            + i32::from(self.bridge_icon())
    }

    /// OTW's update icon in the notification area, when it shows.
    pub(super) fn update_icon_rect(&self) -> Option<Rect> {
        (self.updates.attention().is_some() && self.login.is_none()).then(|| self.tray_slot_rect(self.chevron_slots()))
    }

    /// A slot of the notification area's icons, at the taskbar's scale.
    pub(super) fn tray_slot(&self) -> i32 {
        self.bar_scale().px(TRAY_SLOT)
    }

    /// The icon in slot `slot` of the notification area (^ is slot 0 when
    /// it shows): 16 pixels at 100 %, at the taskbar's scale, centred in
    /// its height (#1772).
    pub(super) fn tray_slot_rect(&self, slot: i32) -> Rect {
        let s = self.bar_scale();
        let tray = self.tray_rect();
        let icon = s.px(16);
        Rect::sized(tray.left + s.px(6) + slot * self.tray_slot(), tray.top + (tray.height() - icon) / 2, icon, icon)
    }

    /// Whether the network icon shows, and what it shows.
    pub(super) fn network_icon(&self) -> Option<wlan::Shown> {
        self.network_shown()
    }

    /// The network's icon, after the update icon.
    pub(super) fn network_icon_rect(&self) -> Option<Rect> {
        self.network_icon()?;
        let slot = self.chevron_slots() + i32::from(self.update_icon_rect().is_some());
        Some(self.tray_slot_rect(slot))
    }

    pub(super) fn tray_rect(&self) -> Rect {
        let s = self.bar_scale();
        let bell = if self.bell_shown() { s.px(notifications::BELL_W) } else { 0 };
        let width = s.px(8) + (self.bar_count() as i32 + self.chevron_slots() + self.own_tray_icons()) * self.tray_slot() + self.layout_indicator_width() + self.clock_width() + bell;
        Rect::new(
            self.screen.0 - s.px(4) - width,
            self.screen.1 - taskbar_height() + s.px(3),
            self.screen.0 - s.px(4),
            self.screen.1 - s.px(3),
        )
    }

    /// Room for the clock: the time (its widest), and the widest date beside
    /// or under it.
    pub(super) fn clock_width(&self) -> i32 {
        let format = self.clock_format();
        let prefs = self.clock_prefs();
        let widest = crate::win32::clock::SystemTime { year: 2026, month: 5, weekday: 3, day: 30, hour: 18, minute: 58, second: 58, millis: 0 };
        let shown = clock::taskbar_clock(&widest, &format, &prefs, self.clock_height());
        // (In the taskbar's scale, #23.)
        let s = self.bar_scale();
        let size = s.text(13);
        let time = glyphs::width_sized(&String::from(&shown.time.replace(|c: char| c.is_ascii_digit(), "8")), true, size);
        let date = shown.date.map_or(0, |date| glyphs::width_sized("Wed 30 May", false, size).max(glyphs::width_sized(&date, false, size)));
        match (shown.two_lines, date) {
            (_, 0) => time + s.px(16),
            (true, date) => time.max(date) + s.px(16),
            (false, date) => date + s.px(10) + time + s.px(16),
        }
    }

    /// The height the clock has inside the taskbar, at 100 % (its lines
    /// are laid out so, then drawn at the taskbar's scale).
    pub(super) fn clock_height(&self) -> i32 {
        TASKBAR_HEIGHT - 6
    }

    /// The user's choices for the clock (seconds, the date, week numbers,
    /// other clocks).
    pub fn clock_prefs(&self) -> clock::Prefs {
        clock::Prefs::of_user(&self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\"))
    }

    /// What decides the taskbar clock's look now.
    pub(super) fn clock_now(&self) -> (i64, crate::win32::clock::format::ClockFormat, bool, bool) {
        let prefs = self.clock_prefs();
        let local = crate::win32::clock::zone::to_local_us(&crate::win32::clock::zone::current(), crate::win32::clock::now_us());
        (clock::clock_key(local, &prefs), self.clock_format(), prefs.seconds, prefs.date)
    }

    /// How the logged-on user likes the clock (24 or 12 hours, the date's order).
    pub fn clock_format(&self) -> crate::win32::clock::format::ClockFormat {
        crate::win32::clock::format::ClockFormat::of_user(&self.user.clone().unwrap_or_else(Token::legacy).hkcu().join("\\"))
    }

    /// Where program icon `index` is: on the taskbar, in the open grid of
    /// hidden icons, or at ^ (`overflow`).
    pub(super) fn tray_icon_rect(&self, index: usize) -> Rect {
        self.program_icon_rect(index)
    }

    /// The clock, left of the bell.
    pub(super) fn clock_rect(&self) -> Rect {
        let tray = self.tray_rect();
        let right = self.bell_rect().map_or(tray.right, |bell| bell.left);
        Rect::new(right - self.clock_width(), tray.top, right, tray.bottom)
    }

    /// Replace the notification-area icons.
    pub fn set_tray(&mut self, tray: Vec<TrayItem>) {
        self.tray = tray;
        if self
            .tray_press
            .is_some_and(|(index, _)| index >= self.tray.len())
        {
            self.tray_press = None;
        }
        if self.tray_popup.is_some_and(|index| index >= self.tray.len()) {
            self.tray_popup = None;
        }
        if matches!(self.tray_focus, Some(tray::TrayIcon::Program(index)) if index >= self.tray.len()) {
            self.tray_focus = None;
        }
        // Which show on the taskbar, which behind ^ (#500).
        self.refresh_tray_places();
        if matches!(self.tray_focus, Some(tray::TrayIcon::Program(index)) if !self.on_bar(index)) || (self.tray_focus == Some(tray::TrayIcon::Chevron) && !self.chevron_shown()) {
            self.tray_focus = None;
        }
    }

    /// Whether the clock needs repainting: the local minute (or second)
    /// is not the one shown, because time went on, jumped (set by hand or
    /// by a time server, or after sleep), the zone or daylight saving
    /// changed, or the user changed how it is written.
    pub fn clock_changed(&self) -> bool {
        self.clock_shown.get() != Some(self.clock_now())
    }

    pub(super) fn task_rects(&self, count: usize) -> Vec<Rect> {
        let s = self.bar_scale();
        let top = self.screen.1 - taskbar_height() + s.px(3);
        let first = self.start_rect().right + s.px(8);
        let available = self.tray_rect().left - s.px(8) - first;
        let width = if count == 0 {
            0
        } else {
            (available / count as i32).min(s.px(180))
        };
        (0..count)
            .map(|i| Rect::sized(first + i as i32 * width, top, width - s.px(4), taskbar_height() - s.px(6)))
            .collect()
    }

    /// The Menu button, at the left of the taskbar.
    pub(super) fn start_rect(&self) -> Rect {
        let s = self.bar_scale();
        Rect::sized(
            s.px(4),
            self.screen.1 - taskbar_height() + s.px(3),
            s.px(76),
            taskbar_height() - s.px(6),
        )
    }

    pub(super) fn dialog_buttons(dialog: &Dialog) -> Vec<(DialogButton, Rect)> {
        let labels: &[DialogButton] = match &dialog.kind {
            DialogKind::Message => &[DialogButton::Ok],
            DialogKind::Confirm(_) => &[DialogButton::Yes, DialogButton::No],
            DialogKind::Run(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::ChooseUrl(_) => &[DialogButton::Ok, DialogButton::Cancel],
            DialogKind::Prompt(_) | DialogKind::Hung(_) => &[DialogButton::Choice(0), DialogButton::Choice(1)],
            DialogKind::Stopped => &[DialogButton::Choice(0)],
            DialogKind::Overwrite => &[DialogButton::Replace, DialogButton::Skip, DialogButton::ReplaceAll, DialogButton::Cancel],
            DialogKind::Conflict(ask) if ask.compare.is_some() => &[DialogButton::Ok, DialogButton::Cancel],
            DialogKind::Conflict(_) => &[DialogButton::Cancel],
        };
        let width = match &dialog.kind {
            DialogKind::Prompt(request) => request
                .choices
                .iter()
                .map(|label| glyphs::width(label) + 28)
                .max()
                .unwrap_or(75)
                .max(75),
            DialogKind::Hung(_) | DialogKind::Stopped => 140,
            // Continue, with the shield.
            DialogKind::Confirm(Confirmed::Elevate(..)) => 100,
            _ => 75,
        };
        let r = dialog.rect;
        let width = if matches!(dialog.kind, DialogKind::Overwrite) { 80 } else { width };
        let total = labels.len() as i32 * (width + 6) - 6;
        let start = if matches!(dialog.kind, DialogKind::Run(_) | DialogKind::Prompt(_) | DialogKind::Extract { .. } | DialogKind::SaveAs { .. } | DialogKind::Overwrite | DialogKind::Hung(_) | DialogKind::Stopped | DialogKind::ChooseUrl(_) | DialogKind::Conflict(_) | DialogKind::Confirm(Confirmed::Elevate(..))) {
            r.right - 12 - total
        } else {
            r.left + (r.width() - total) / 2
        };
        let top = r.bottom - 12 - 23;
        labels
            .iter()
            .enumerate()
            .map(|(i, b)| (*b, Rect::sized(start + i as i32 * (width + 6), top, width, 23)))
            .collect()
    }

    /// Show the next system prompt (`win32::prompt`) when no other dialog
    /// is open. Returns whether one is now shown (the screen changed).
    pub fn poll_prompts(&mut self) -> bool {
        let mut changed = self.refresh_firewall();
        changed |= self.poll_wallpaper();
        changed |= self.poll_look(crate::shell::now());
        changed |= self.poll_night(crate::shell::now());
        changed |= self.tick_settings();
        changed |= self.tick_panel(crate::shell::now());
        changed |= self.tick_notice(crate::shell::now());
        changed |= self.tick_overflow(crate::shell::now());
        changed |= self.tick_bluetooth_notices(crate::shell::now());
        changed |= self.tick_net(crate::shell::now());
        changed |= self.tick_updates();
        changed |= self.tick_tasks();
        changed |= self.tick_startup();
        // Folders and pages programs asked for (not over the log-on
        // screen: they wait).
        if self.login.is_none() && !self.secure_shown() {
            while let Some(request) = crate::win32::explorer::take_next() {
                changed |= self.show_requested(request);
            }
        }
        // An elevation prompt whose asker ended goes away.
        if self.elevation.as_ref().is_some_and(|screen| !prompt::is_shown(screen.id)) {
            self.elevation = None;
            changed = true;
        }
        // Prompts wait for the desktop: not over the log-on screen.
        if self.dialog.is_none() && self.login.is_none() && self.elevation.is_none() {
            if let Some(request) = prompt::take_next() {
                self.show_prompt(request);
                changed = true;
            }
        }
        changed
    }

    /// Show a system prompt as a dialog on top of everything.
    pub fn show_prompt(&mut self, request: prompt::Request) {
        if matches!(request.kind, prompt::Kind::Elevation { .. }) {
            return self.show_elevation(request);
        }
        let mut text = request.text.clone();
        if !request.app_name.is_empty() {
            text.push_str(&format!("\n\nName: {}", request.app_name));
        }
        if !request.app_path.is_empty() {
            text.push_str(&format!("\nPath: {}", request.app_path));
        }
        let title = request.title.clone();
        self.commit_rename();
        self.menu = None;
        self.dialog = Some(self.make_dialog(&title, &text, DialogKind::Prompt(request)));
    }

    /// The system prompt being shown.
    pub fn prompt_shown(&self) -> Option<&prompt::Request> {
        match &self.dialog.as_ref()?.kind {
            DialogKind::Prompt(request) => Some(request),
            _ => None,
        }
    }

    /// Where a dialog button is, by its label (scripted input and tests).
    pub fn dialog_button_rect(&self, label: &str) -> Option<Rect> {
        let dialog = self.dialog.as_ref()?;
        Self::dialog_buttons(dialog)
            .into_iter()
            .find(|(button, _)| Self::button_label(dialog, *button).replace('&', "") == label)
            .map(|(_, rect)| rect)
    }

    pub(super) fn button_label(dialog: &Dialog, button: DialogButton) -> String {
        match (button, &dialog.kind) {
            (DialogButton::Ok, DialogKind::Extract { .. }) => "E&xtract".into(),
            (DialogButton::Ok, DialogKind::SaveAs { .. }) => "&Save".into(),
            (DialogButton::Ok, DialogKind::Conflict(_)) => "&Continue".into(),
            // Explorer's "Access Denied": Continue (with the shield) asks
            // for an administrator.
            (DialogButton::Yes, DialogKind::Confirm(Confirmed::Elevate(..))) => "&Continue".into(),
            (DialogButton::No, DialogKind::Confirm(Confirmed::Elevate(..))) => "Cancel".into(),
            (DialogButton::Ok, _) => "OK".into(),
            (DialogButton::Replace, _) => "&Replace".into(),
            (DialogButton::ReplaceAll, _) => "Replace &all".into(),
            (DialogButton::Skip, _) => "&Skip".into(),
            (DialogButton::Cancel, _) => "Cancel".into(),
            (DialogButton::Yes, _) => "&Yes".into(),
            (DialogButton::No, _) => "&No".into(),
            (DialogButton::Choice(index), DialogKind::Prompt(request)) => request.choices[index.min(1)].replace('&', "&&"),
            (DialogButton::Choice(0), DialogKind::Hung(_)) => "&Close the program".into(),
            (DialogButton::Choice(_), DialogKind::Hung(_)) => "&Wait".into(),
            (DialogButton::Choice(_), DialogKind::Stopped) => "&Close program".into(),
            (DialogButton::Choice(_), _) => String::new(),
        }
    }

    pub(super) fn dialog_close_rect(dialog: &Dialog) -> Rect {
        Rect::sized(
            dialog.rect.right - 3 - CAPTION_BUTTON,
            dialog.rect.top + 3,
            CAPTION_BUTTON,
            CAPTION,
        )
    }

    /// The Run dialog's suggestions, a row each under its box.
    pub(super) fn run_list_rects(dialog: &Dialog) -> Vec<Rect> {
        let DialogKind::Run(run) = &dialog.kind else {
            return Vec::new();
        };
        let edit = Self::dialog_edit_rect(dialog);
        (0..run.list.len() as i32).map(|i| Rect::new(edit.left, edit.bottom + 1 + i * 18, edit.right, edit.bottom + 1 + (i + 1) * 18)).collect()
    }

    /// Where the URL chooser's list starts: under the text (left, top, right).
    pub(super) fn chooser_area(dialog: &Dialog) -> (i32, i32, i32) {
        let top = dialog.rect.top + 3 + CAPTION + 14 + dialog.lines.len() as i32 * 15 + 6;
        (dialog.rect.left + 16, top, dialog.rect.right - 16)
    }

    /// The URL chooser's program rows and its check box, when it is shown
    /// (scripted input and tests).
    pub fn url_chooser_rects(&self) -> Option<(Vec<Rect>, Rect)> {
        let dialog = self.dialog.as_ref()?;
        let DialogKind::ChooseUrl(chooser) = &dialog.kind else { return None };
        let (left, top, right) = Self::chooser_area(dialog);
        Some((chooser.rows(left, top, right), chooser.always_rect(left, top, right)))
    }

    /// The URL chooser shown, if it is.
    pub fn url_chooser(&self) -> Option<&url_chooser::Chooser> {
        match &self.dialog.as_ref()?.kind {
            DialogKind::ChooseUrl(chooser) => Some(chooser),
            _ => None,
        }
    }

    pub(super) fn dialog_edit_rect(dialog: &Dialog) -> Rect {
        let top = dialog.rect.top + 3 + CAPTION + 14 + dialog.lines.len() as i32 * 15 + 8;
        let left = if matches!(dialog.kind, DialogKind::Extract { .. } | DialogKind::SaveAs { .. }) { 16 } else { 60 };
        Rect::new(dialog.rect.left + left, top, dialog.rect.right - 14, top + 21)
    }

    pub(super) fn rename_rect(&self, rename: &Rename) -> Option<Rect> {
        let width = glyphs::width(&rename.edit.text) + 8;
        match rename.place {
            Place::Explorer => {
                let e = self.explorer.as_ref()?;
                let rows = self.rows_rect(e);
                let row = rename.index.checked_sub(e.scroll)? as i32;
                let left = rows.left + 20;
                Some(Rect::new(
                    left,
                    rows.top + row * ROW_HEIGHT,
                    (left + width.max(40)).min(rows.left + self.name_width(e)),
                    rows.top + (row + 1) * ROW_HEIGHT,
                ))
            }
            Place::Desktop => {
                // (At the shell's scale, as the desktop's icons, #1772.)
                let s = self.bar_scale();
                let cell = self.icon_cell(rename.index);
                let width = (glyphs::width_sized(&rename.edit.text, false, s.text(13)) + s.px(8)).clamp(s.px(40), s.px(CELL_WIDTH + 30));
                let left = cell.left + (cell.width() - width) / 2;
                Some(Rect::sized(left, self.label_top(cell).0, width, s.px(17)))
            }
        }
    }
}
