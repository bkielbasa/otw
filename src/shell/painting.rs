//! Painting the desktop, folder windows, the taskbar, the tray and dialogs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

impl Shell {
    // ── Painting ─────────────────────────────────────────────────────────

    pub fn paint(&self, surface: &mut Surface, layer: Layer, tasks: &[Task]) {
        self.caret_phase();
        let clip = Region::from_rect(surface.bounds());
        let mut p = Painter {
            surface,
            clip,
            ox: 0,
            oy: 0,
            mirror: None,
        };
        if let Some(screen) = &self.power {
            // Over everything, programs' windows too.
            if layer == Layer::Top {
                screen.paint(&mut p, self.screen);
            }
            return;
        }
        if let Some(screen) = &self.elevation {
            // Over everything, programs' windows too.
            if layer == Layer::Top {
                screen.paint(&mut p, self.screen);
                self.paint_field_menu(&mut p);
            }
            return;
        }
        if let Some(login) = &self.login {
            // Over everything, programs' windows too.
            if layer == Layer::Top {
                login.paint(&mut p, self.screen);
                self.paint_login_layout(&mut p);
                self.paint_field_menu(&mut p);
                self.paint_layout_switcher(&mut p);
            }
            return;
        }
        match layer {
            Layer::Background => {
                self.paint_desktop(&mut p);
                let settings_behind = self.focus != Focus::Settings;
                let paint_settings = |p: &mut Painter<'_>| {
                    if let Some(window) = self.settings.as_ref().filter(|_| settings_behind) {
                        window.paint(p);
                    }
                };
                if self.settings_over_explorer {
                    if !self.foreground_explorer() {
                        self.paint_explorer(&mut p);
                    }
                    paint_settings(&mut p);
                } else {
                    paint_settings(&mut p);
                    if !self.foreground_explorer() {
                        self.paint_explorer(&mut p);
                    }
                }
            }
            Layer::Foreground => {
                if self.foreground_explorer() {
                    self.paint_explorer(&mut p);
                }
                if let Some(window) = self.settings.as_ref().filter(|_| self.focus == Focus::Settings) {
                    window.paint(&mut p);
                }
            }
            Layer::Top => {
                if let Some(window) = &self.taskmgr {
                    window.paint(&mut p, self.taskmgr_focus);
                }
                if self.viewer.over_markup {
                    self.paint_markup(&mut p);
                    self.paint_viewer(&mut p);
                } else {
                    self.paint_viewer(&mut p);
                    self.paint_markup(&mut p);
                }
                self.paint_dock(&mut p, tasks);
                self.paint_tray(&mut p);
                self.paint_panel(&mut p);
                self.paint_centre(&mut p);
                self.paint_notice(&mut p);
                // The Menu (#1797), under its own menus.
                self.paint_grid(&mut p);
                if let Some(open) = self.menu.as_ref().filter(|m| m.owner != MenuOwner::Field) {
                    popup::paint(&mut p, &open.menu);
                }
                self.paint_job(&mut p);
                if let Some(dialog) = &self.dialog {
                    self.paint_dialog(&mut p, dialog);
                }
                // The launcher, over everything.
                self.paint_launcher(&mut p);
                // Clipboard history (Win+V).
                self.paint_clip_history(&mut p);
                // A text box's menu, over its box's owner.
                self.paint_field_menu(&mut p);
                // The screenshot overlay (or its countdown), over that.
                self.paint_capture(&mut p);
                // Win+Space's list of layouts, while the logo key is held.
                self.paint_layout_switcher(&mut p);
                // Alt+Tab's windows, while Alt is held.
                self.paint_switcher(&mut p);
            }
        }
    }

    pub(super) fn paint_field_menu(&self, p: &mut Painter<'_>) {
        if let Some(open) = self.menu.as_ref().filter(|m| m.owner == MenuOwner::Field) {
            popup::paint(p, &open.menu);
        }
    }

    pub(super) fn paint_desktop(&self, p: &mut Painter<'_>) {
        // The background, made for the screen when it changed.
        match &self.wallpaper_view {
            Some(view) if (view.width, view.height) == (p.surface.width, p.surface.height) && (p.ox, p.oy) == (0, 0) => {
                p.surface.pixels.copy_from_slice(&view.pixels);
            }
            _ => {
                let height = self.screen.1.max(1);
                for y in 0..self.screen.1 {
                    p.hline(0, self.screen.0, y, theme::desktop_shade(y, height));
                }
            }
        }
        let chosen = self.selected_indices(Place::Desktop);
        // (At the shell's scale, #1772: the icons the next larger bitmap
        // where 32 would be stretched.)
        let s = self.bar_scale();
        let size = s.text(13);
        let source = if s.px(32) > 32 { 48 } else { 32 };
        for (index, icon) in self.icons.iter().enumerate() {
            let cell = self.icon_cell(index);
            let selected = chosen.contains(&index);
            let lines = Self::label_lines(&icon.label, s);
            let (label_top, pitch) = self.label_top(cell);
            if selected {
                let hit = self.icon_hit(index);
                let bottom = label_top + lines.len() as i32 * pitch + s.px(4);
                theme::rounded(
                    p,
                    Rect::new(hit.left, hit.top, hit.right, bottom.min(hit.bottom)),
                    s.px(4),
                    if self.focus == Focus::Desktop {
                        theme::desktop_selection()
                    } else {
                        theme::desktop_selection_inactive()
                    },
                );
            }
            let (image, overlay) = match &icon.target {
                Target::Computer => (icons::builtin(Builtin::Computer), false),
                Target::Path(path) => self.icon_for(path, icon.is_dir, source, 0),
            };
            let at = self.icon_image_rect(index);
            icons::draw(p, &image, at.left, at.top, at.width(), false);
            if overlay {
                icons::draw_shortcut_overlay(p, at.left, at.top, at.width());
            }
            if self
                .rename
                .as_ref()
                .is_some_and(|r| r.place == Place::Desktop && r.index == index)
            {
                continue;
            }
            for (line_index, line) in lines.iter().enumerate() {
                let text = String::from(line);
                let width = glyphs::width_sized(&text, false, size);
                let x = cell.left + (cell.width() - width) / 2;
                let y = label_top + line_index as i32 * pitch;
                // A shadow keeps labels readable on any background.
                let shadow = s.px(1);
                p.utext_sized(x + shadow, y + shadow, &text, 0x000000, false, size);
                p.utext_sized(x, y, &text, theme::desktop_text(), false, size);
            }
        }
        if let Some(rename) = self.rename.as_ref().filter(|r| r.place == Place::Desktop) {
            self.paint_edit(p, rename, true);
        }
    }

    pub(super) fn paint_edit(&self, p: &mut Painter<'_>, rename: &Rename, border: bool) {
        let Some(rect) = self.rename_rect(rename) else {
            return;
        };
        paint_edit_box_scaled(p, rect, &rename.edit, border, self.rename_scale(rename));
    }

    /// The scale a name being changed is drawn at: the desktop's icons'
    /// (the shell's), 100 % in a folder window (#1772).
    pub(super) fn rename_scale(&self, rename: &Rename) -> panel::Scale {
        if rename.place == Place::Desktop { self.bar_scale() } else { panel::Scale::NORMAL }
    }

    /// A window's frame and caption, as the window system draws programs'
    /// windows: a one-pixel outline (the accent while in use), the caption
    /// the frame's colour, flat buttons.
    pub(super) fn paint_frame(
        p: &mut Painter<'_>,
        r: Rect,
        caption: Rect,
        title: &str,
        icon: Option<&Bitmap>,
        active: bool,
        buttons: &[(Rect, u8)],
    ) {
        p.fill(r, theme::surface());
        let fill = theme::caption(active);
        p.fill(
            Rect::new(r.left, r.top, r.right, caption.bottom),
            fill,
        );
        p.outline(Rect::new(r.left + 1, r.top + 1, r.right - 1, r.bottom - 1), fill);
        p.outline(Rect::new(r.left + 2, r.top + 2, r.right - 2, r.bottom - 2), fill);
        p.outline(r, theme::frame_outline(active));
        let mut text_x = caption.left + 6;
        if let Some(icon) = icon {
            icons::draw(p, icon, caption.left + 2, caption.top + 1, 16, false);
            text_x = caption.left + 23;
        }
        let limit = buttons
            .iter()
            .map(|(rect, _)| rect.left)
            .min()
            .unwrap_or(caption.right);
        let shown = fit(title, limit - text_x - 6);
        p.utext(
            text_x,
            caption.top + (caption.height() - 13) / 2,
            &shown,
            theme::caption_text(active),
            false,
        );
        for (rect, glyph) in buttons {
            theme::caption_button(p, *rect, *glyph, active, false);
        }
    }

    pub(super) fn paint_explorer(&self, p: &mut Painter<'_>) {
        self.paint_explorer_window(p, false);
    }

    /// The folder window; `minimized`: also while it is minimized, as it
    /// would look (Alt+Tab's picture of it, #870).
    pub(super) fn paint_explorer_window(&self, p: &mut Painter<'_>, minimized: bool) {
        let Some(e) = self.explorer.as_ref().filter(|e| minimized || !e.minimized) else {
            return;
        };
        let volume = self.volume.as_ref();
        let active = self.focus == Focus::Explorer;
        let r = e.rect;
        let title = volume.map(|v| v.title(&e.path)).unwrap_or_default();
        Self::paint_frame(
            p,
            r,
            Self::caption_rect(e),
            &title,
            Some(&icons::builtin(Builtin::Folder)),
            active,
            &[
                (Self::close_rect(e), theme::GLYPH_CLOSE),
                (
                    Self::max_rect(e),
                    if e.restore.is_some() {
                        theme::GLYPH_RESTORE
                    } else {
                        theme::GLYPH_MAXIMIZE
                    },
                ),
                (Self::min_rect(e), theme::GLYPH_MINIMIZE),
            ],
        );
        // Menu bar.
        let hot_bar = match self.menu.as_ref().map(|m| m.owner) {
            Some(MenuOwner::Bar(index)) => Some(index),
            _ => None,
        };
        for (index, (rect, label)) in self.bar_rects().iter().zip(BAR_MENUS).enumerate() {
            if hot_bar == Some(index) {
                theme::rounded(p, *rect, 3, theme::menu_hot());
            }
            p.umnemonic(
                rect.left + 6,
                rect.top + 2,
                label,
                theme::text(),
            );
        }
        // Up button and address box.
        let up = Self::up_rect(e);
        let can_go_up = volume.and_then(|v| v.parent(&e.path)).is_some();
        theme::rounded(p, up, 3, theme::raised());
        let arrow = if can_go_up {
            theme::text()
        } else {
            theme::text_disabled()
        };
        let (ax, ay) = (up.left + up.width() / 2, up.top + 6);
        for i in 0..5 {
            p.pixel(ax - i, ay + i, arrow);
            p.pixel(ax + i, ay + i, arrow);
        }
        p.vline(ax, ay, ay + 11, arrow);
        p.utext(r.left + 40, up.top + 4, "Address", theme::text_dim(), false);
        let address = Self::address_rect(e);
        theme::rounded_box(p, address, 3, theme::well(), theme::border());
        let address_text = volume.map(|v| v.guest_path(&e.path)).unwrap_or_default();
        with_clip(p, address.inflate(-3, -2), |p| {
            icons::draw(
                p,
                &icons::builtin(if e.path.is_empty() {
                    Builtin::Drive
                } else {
                    Builtin::Folder
                }),
                address.left + 4,
                address.top + 2,
                16,
                false,
            );
            p.utext(
                address.left + 24,
                address.top + 4,
                &address_text,
                theme::text(),
                false,
            );
        });
        // List view.
        let list = Self::list_rect(e);
        p.fill(list, theme::well());
        p.hline(list.left, list.right, list.top, theme::border());
        let inner = list.inflate(-2, -2);
        let rows = self.rows_rect(e);
        let name_width = self.name_width(e);
        let header = Rect::new(inner.left, inner.top, rows.right, inner.top + ROW_HEIGHT);
        let columns = [
            ("Name", rows.left, rows.left + name_width),
            ("Size", rows.left + name_width, rows.left + name_width + 80),
            ("Type", rows.left + name_width + 80, rows.right),
        ];
        with_clip(p, inner, |p| {
            for (index, (label, left, _right)) in columns.into_iter().enumerate() {
                if index > 0 {
                    p.vline(left, header.top + 3, header.bottom - 3, theme::border());
                }
                p.utext(
                    left + 6,
                    header.top + 2,
                    label,
                    theme::text_dim(),
                    false,
                );
            }
            p.hline(header.left, header.right, header.bottom - 1, theme::border());
        });
        let chosen = self.selected_indices(Place::Explorer);
        with_clip(p, rows, |p| {
            for (row, index) in (e.scroll..e.entries.len()).enumerate() {
                let entry = &e.entries[index];
                let top = rows.top + row as i32 * ROW_HEIGHT;
                if top >= rows.bottom {
                    break;
                }
                let renaming = self
                    .rename
                    .as_ref()
                    .is_some_and(|r| r.place == Place::Explorer && r.index == index);
                let selected = chosen.contains(&index);
                if selected {
                    // The whole row is selected.
                    theme::rounded(
                        p,
                        Rect::new(rows.left, top, rows.right - 2, top + ROW_HEIGHT),
                        3,
                        if active {
                            theme::selection()
                        } else {
                            theme::selection_inactive()
                        },
                    );
                }
                let path = join(&e.path, &entry.name);
                let (icon, overlay) = self.icon_for(&path, entry.is_dir, 16, 0);
                icons::draw(p, &icon, rows.left + 3, top, 16, false);
                if overlay {
                    icons::draw_shortcut_overlay(p, rows.left + 3, top, 16);
                }
                let name = fit(&entry.name, name_width - 26);
                if !renaming {
                    p.utext(rows.left + 23, top + 2, &name, theme::text(), false);
                }
                let dim = if selected { theme::text() } else { theme::text_dim() };
                if !entry.is_dir {
                    let size = String::from(&size_text(entry.size));
                    p.utext(
                        rows.left + name_width + 74 - glyphs::width(&size),
                        top + 2,
                        &size,
                        dim,
                        false,
                    );
                }
                p.utext(
                    rows.left + name_width + 86,
                    top + 2,
                    &fit(&type_name(entry), rows.right - rows.left - name_width - 90),
                    dim,
                    false,
                );
            }
        });
        if let Some(rename) = self.rename.as_ref().filter(|r| r.place == Place::Explorer) {
            with_clip(p, rows, |p| self.paint_edit(p, rename, true));
        }
        if self.overflows(e) {
            let bar = self.scroll_rect(e);
            let visible = self.visible_rows(e) as u32;
            // (The desktop's own explorer: Windows' own sizes.)
            user::draw_scroll_bar_arrows(
                p,
                bar,
                true,
                user::SCROLL_SIZE,
                0,
                e.entries.len() as i32 - 1,
                e.scroll as i32,
                visible,
                0,
            );
        }
        // Status bar.
        let status = Rect::new(
            r.left + 3,
            r.bottom - 3 - STATUS_BAR,
            r.right - 3,
            r.bottom - 3,
        );
        p.hline(status.left, status.right, status.top, theme::border());
        let left = Rect::new(
            status.left,
            status.top + 2,
            status.left + status.width() * 2 / 3,
            status.bottom,
        );
        let right = Rect::new(left.right + 2, status.top + 2, status.right, status.bottom);
        p.vline(right.left - 1, right.top + 2, right.bottom - 2, theme::border());
        let (count_text, size) = match e.selected.and_then(|i| e.entries.get(i)) {
            Some(_) if chosen.len() > 1 => (
                format!("{} object(s) selected", chosen.len()),
                size_text(chosen.iter().filter_map(|&i| e.entries.get(i)).map(|e| e.size).sum()),
            ),
            Some(entry) => (
                "1 object(s) selected".to_string(),
                if entry.is_dir {
                    String::new()
                } else {
                    size_text(entry.size)
                },
            ),
            None => (
                format!("{} object(s)", e.entries.len()),
                size_text(e.entries.iter().map(|e| e.size).sum()),
            ),
        };
        let count_text = if volume.is_some_and(|v| !v.writable()) || e.zip.is_some() {
            format!("{count_text} (read-only)")
        } else {
            count_text
        };
        with_clip(p, left.inflate(-2, -1), |p| {
            p.utext(
                left.left + 6,
                left.top + 2,
                &count_text,
                theme::text_dim(),
                false,
            );
        });
        with_clip(p, right.inflate(-2, -1), |p| {
            p.utext(
                right.left + 6,
                right.top + 2,
                &size,
                theme::text_dim(),
                false,
            );
        });
    }

    /// What the pointer rests on in the notification area: an icon, or the
    /// clock (`usize::MAX`).
    pub(super) fn hover_target(&self) -> Option<usize> {
        let (x, y) = self.hover?;
        self.program_icon_at(x, y)
            .or_else(|| self.chevron_rect().is_some_and(|r| r.contains(x, y)).then_some(overflow::HOVER))
            .or_else(|| self.update_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(usize::MAX - 1))
            .or_else(|| self.network_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(usize::MAX - 2))
            .or_else(|| self.bluetooth_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(bluetooth::TRAY_HOVER))
            .or_else(|| self.speaker_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(sound::TRAY_HOVER))
            .or_else(|| self.microphone_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(sound::MIC_HOVER))
            .or_else(|| self.bridge_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(test_bridge::TRAY_HOVER))
            .or_else(|| self.layout_icon_rect().is_some_and(|r| r.contains(x, y)).then_some(layouts::TRAY_HOVER))
            .or_else(|| self.clock_rect().contains(x, y).then_some(usize::MAX))
            .or_else(|| self.bell_rect().is_some_and(|r| r.contains(x, y)).then_some(BELL_HOVER))
    }

    pub(super) fn paint_tray(&self, p: &mut Painter<'_>) {
        let tray = self.tray_rect();
        if let Some(rect) = self.update_icon_rect() {
            icons::draw(p, &icons::builtin(Builtin::Update), rect.left, rect.top, rect.width(), false);
        }
        if let (Some(rect), Some(shown)) = (self.network_icon_rect(), self.network_icon()) {
            icons::draw(p, &icons::network(shown, crate::platform::wifi::status().present), rect.left, rect.top, rect.width(), false);
        }
        self.paint_bluetooth_icon(p);
        self.paint_speaker_icon(p);
        self.paint_microphone_icon(p);
        self.paint_bridge_icon(p);
        self.paint_layout_icon(p);
        self.paint_bell(p);
        self.paint_chevron(p);
        self.paint_bar_icons(p);
        self.paint_overflow(p);
        self.clock_shown.set(Some(self.clock_now()));
        let local = crate::win32::clock::local_now();
        let clock_rect = self.clock_rect();
        let format = self.clock_format();
        let shown = clock::taskbar_clock(&local, &format, &self.clock_prefs(), self.clock_height());
        let time = String::from(&shown.time);
        // (At the taskbar's scale, #23.)
        let s = self.bar_scale();
        let size = s.text(13);
        if shown.two_lines {
            let date = String::from(shown.date.as_deref().unwrap_or_default());
            let line = s.px(clock::TASKBAR_LINE);
            let top = clock_rect.top + (clock_rect.height() - 2 * line) / 2;
            let right = clock_rect.right - s.px(8);
            p.utext_sized(right - glyphs::width_sized(&time, true, size), top, &time, theme::text(), true, size);
            p.utext_sized(right - glyphs::width_sized(&date, false, size), top + line, &date, theme::text_dim(), false, size);
        } else {
            let y = clock_rect.top + (clock_rect.height() - size) / 2;
            let time_x = clock_rect.right - s.px(8) - glyphs::width_sized(&time, true, size);
            p.utext_sized(time_x, y, &time, theme::text(), true, size);
            if let Some(date) = &shown.date {
                let date = String::from(date);
                p.utext_sized(time_x - s.px(10) - glyphs::width_sized(&date, false, size), y, &date, theme::text_dim(), false, size);
            }
        }

        // Tooltip: the icon's tip, or the date (and the other clocks) over
        // the clock (not over a program's icon just clicked: its menu
        // shows instead; none while the notification centre is open over
        // that corner).
        let tip = match self.hover_target().filter(|t| self.tray_popup_clicked != Some(*t) && self.notify.centre.is_none()) {
            Some(usize::MAX) => self.tray_tip(tray::TrayIcon::Clock),
            Some(BELL_HOVER) => self.bell_tip(),
            Some(index) if index == usize::MAX - 1 => self.updates.attention().unwrap_or_default(),
            Some(index) if index == usize::MAX - 2 => self.network_tip(),
            Some(bluetooth::TRAY_HOVER) => bluetooth::tray_tip(),
            Some(sound::TRAY_HOVER) => crate::audio::mixer::with(|m| sound::tray_tip(m.volume, m.muted)),
            Some(sound::MIC_HOVER) => self.mic_seen.tip(),
            Some(test_bridge::TRAY_HOVER) => test_bridge::TIP.to_owned(),
            Some(layouts::TRAY_HOVER) => layouts::tip(self.layouts.active()),
            // (Not over its own grid.)
            Some(overflow::HOVER) if !self.overflow_open() => overflow::NAME.to_owned(),
            Some(overflow::HOVER) => String::new(),
            // (A program that draws its own: none.)
            Some(index) => self
                .tray
                .get(index)
                .filter(|item| !item.own_tip)
                .map(|item| item.tip.clone())
                .unwrap_or_default(),
            None => String::new(),
        };
        // The icon with the keyboard (Win+B): a ring, and its tip.
        let focused = self.overflow_focused().or_else(|| self.tray_focus.and_then(|icon| Some((self.tray_tip(icon), self.tray_icon_rect_of(icon)?))));
        if let Some((_, rect)) = &focused {
            panel::ring(p, *rect, s);
        }
        // Above the icon in the grid of hidden icons, else the taskbar.
        let tip_top = match &focused {
            Some((_, rect)) => rect.top.min(tray.top),
            None => self.tip_top(tray.top),
        };
        let (tip, at) = match focused {
            Some((tip, rect)) => (tip, Some((rect.left + rect.width() / 2, rect.top))),
            // No tip over an open panel, nor while an icon is dragged.
            None if self.quick.is_some() || self.overflow.drag.is_some() => (String::new(), None),
            None => (tip, self.hover),
        };
        if let (false, Some((x, _))) = (tip.is_empty(), at) {
            let rect = tip_rect(&tip, x, tip_top, self.screen, s);
            theme::rounded_box(p, rect, s.px(4), theme::raised(), theme::border());
            for (n, line) in tip.split('\n').enumerate() {
                p.utext_sized(rect.left + s.px(8), rect.top + s.px(5) + s.px(16) * n as i32, line, theme::text(), false, size);
            }
        }
        self.paint_overflow_over(p);
    }

    pub(super) fn paint_taskbar(&self, p: &mut Painter<'_>, tasks: &[Task]) {
        let top = self.screen.1 - taskbar_height();
        p.fill(
            Rect::new(0, top, self.screen.0, self.screen.1),
            theme::taskbar(),
        );
        p.hline(0, self.screen.0, top, theme::taskbar_edge());
        // The Menu button: four squares and its name.
        let start = self.start_rect();
        let open = self
            .menu
            .as_ref()
            .is_some_and(|m| m.owner == MenuOwner::Start);
        // (At the taskbar's scale, #23.)
        let s = self.bar_scale();
        let size = s.text(13);
        if open {
            theme::rounded(p, start, s.px(4), theme::taskbar_active());
        }
        let (gx, gy) = (start.left + s.px(9), start.top + start.height() / 2 - s.px(5));
        for (dx, dy) in [(0, 0), (6, 0), (0, 6), (6, 6)] {
            p.fill(Rect::sized(gx + s.px(dx), gy + s.px(dy), s.px(5), s.px(5)), theme::accent());
        }
        p.utext_sized(
            start.left + s.px(28),
            start.top + (start.height() - size) / 2,
            "Menu",
            theme::text(),
            true,
            size,
        );

        // The icons: the large one when the small would be stretched.
        let icon = s.px(16);
        let icon_size = if icon > 16 { 32 } else { 16 };
        let mut buttons: Vec<(String, bool, Bitmap)> = Vec::new();
        let mut flashing: Vec<bool> = Vec::new();
        if let Some(e) = &self.explorer {
            let title = self.volume.as_ref().map(|v| v.title(&e.path)).unwrap_or_default();
            buttons.push((
                title,
                self.focus == Focus::Explorer,
                icons::builtin(Builtin::Folder),
            ));
            flashing.push(false);
        }
        for task in tasks {
            // Its window's own icon, else its program's (#870).
            let program = self.window_icon(task.icon.as_ref(), &task.program, &task.path, icon_size);
            buttons.push((
                task.label.clone(),
                task.active && self.focus == Focus::Program,
                program,
            ));
            flashing.push(task.flashing);
        }
        // Each program has a window in use of its own; only the front one
        // (the last) is the window in use on the screen.
        if let Some(front) = buttons.iter().rposition(|(_, active, _)| *active) {
            for (index, button) in buttons.iter_mut().enumerate() {
                button.1 &= index == front;
            }
        }
        for (((label, active, program_icon), rect), flash) in buttons.iter().zip(self.task_rects(buttons.len())).zip(flashing) {
            let line = s.px(2);
            if flash && !*active {
                // Wants the user's attention: lit until it is used.
                theme::rounded(p, rect, s.px(4), theme::taskbar_flash());
                p.fill(Rect::new(rect.left + s.px(4), rect.bottom - line, rect.right - s.px(4), rect.bottom), theme::taskbar_flash_line());
            } else if *active {
                theme::rounded(p, rect, s.px(4), theme::taskbar_active());
                // The window in use: an accent line under its button.
                let mid = rect.left + rect.width() / 2;
                p.fill(
                    Rect::new(mid - s.px(8), rect.bottom - line, mid + s.px(8), rect.bottom),
                    theme::accent(),
                );
            } else {
                // Running, not in use: a short grey line.
                let mid = rect.left + rect.width() / 2;
                p.fill(
                    Rect::new(mid - s.px(3), rect.bottom - line, mid + s.px(3), rect.bottom),
                    theme::text_disabled(),
                );
            }
            icons::draw(
                p,
                program_icon,
                rect.left + s.px(7),
                rect.top + (rect.height() - icon) / 2,
                icon,
                false,
            );
            with_clip(p, rect.inflate(-s.px(3), 0), |p| {
                p.utext_sized(
                    rect.left + s.px(29),
                    rect.top + (rect.height() - size) / 2,
                    &glyphs::fit_by(label, rect.width() - s.px(36), |t| glyphs::width_sized(t, false, size)),
                    if *active { theme::text() } else { theme::text_dim() },
                    false,
                    size,
                );
            });
        }
    }

    /// The icon a program's window shows by on the taskbar and in
    /// Alt+Tab's switcher, `size` pixels (16, or 32): its own (`icon`:
    /// the small one and the large one), else its program's file's
    /// (`program`: its file name; `path`: its whole path), else the one
    /// every program without an icon has.
    pub(super) fn window_icon(&self, icon: Option<&(Bitmap, Bitmap)>, program: &str, path: &str, size: i32) -> Bitmap {
        match icon {
            Some((small, large)) => if size <= 16 { small.clone() } else { large.clone() },
            None if program.is_empty() && path.is_empty() => icons::builtin(Builtin::Program),
            None => self.program_icon_sized(program, path, size),
        }
    }

    /// Icon of the running program, `size` pixels, read from its file:
    /// the one at `path` (its whole path, when known), else found by its
    /// file name in the system folder or the volume's root.
    pub(super) fn program_icon_sized(&self, name: &str, path: &str, size: i32) -> Bitmap {
        let exists = |path: &VolPath| self.volume.as_ref().is_some_and(|v| v.exists(path));
        let whole = Some(volume::from_guest(path)).filter(|p| !p.is_empty() && exists(p));
        let path = whole.unwrap_or_else(|| {
            let path = join(&parse_path(setup::WINDOWS), name);
            if exists(&path) { path } else { vec![name.to_string()] }
        });
        self.icon_for(&path, false, size, 0).0
    }

    /// The URL chooser's programs (their icons and names, the one chosen
    /// highlighted) and its check box.
    pub(super) fn paint_url_chooser(&self, p: &mut Painter<'_>, dialog: &Dialog, chooser: &url_chooser::Chooser) {
        let (left, top, right) = Self::chooser_area(dialog);
        for (index, (row, choice)) in chooser.rows(left, top, right).into_iter().zip(&chooser.choices).enumerate() {
            if index == chooser.selected {
                theme::rounded(p, row.inflate(0, -2), 4, theme::selection());
            }
            let program = parse_path(&crate::win32::assoc::split_command(&choice.command).0);
            let icon = self.icon_for(&program, false, 32, 0).0;
            icons::draw(p, &icon, row.left + 6, row.top + (row.height() - 32) / 2, 32, false);
            with_clip(p, row.inflate(-2, 0), |p| {
                p.utext(row.left + 48, row.top + (row.height() - 13) / 2, &choice.name, theme::text(), index == chooser.selected);
            });
        }
        let check = chooser.always_rect(left, top, right);
        let tick = Rect::sized(check.left, check.top + (check.height() - 14) / 2, 14, 14);
        if chooser.always {
            theme::rounded(p, tick, 3, theme::accent_strong());
            p.utext(tick.left + 3, tick.top, "x", 0xFFFFFF, true);
        } else {
            theme::rounded_box(p, tick, 3, theme::well(), theme::border());
        }
        p.umnemonic(tick.right + 8, check.top + (check.height() - 13) / 2, &chooser.always_label(), theme::text());
    }

    pub(super) fn paint_dialog(&self, p: &mut Painter<'_>, dialog: &Dialog) {
        let r = dialog.rect;
        let caption = Rect::new(r.left + 3, r.top + 3, r.right - 3, r.top + 3 + CAPTION);
        Self::paint_frame(
            p,
            r,
            caption,
            &dialog.title,
            None,
            true,
            &[(Self::dialog_close_rect(dialog), theme::GLYPH_CLOSE)],
        );
        let mut y = r.top + 3 + CAPTION + 14;
        let prompt = matches!(dialog.kind, DialogKind::Prompt(_));
        for (index, line) in dialog.lines.iter().enumerate() {
            // A prompt's first line is its headline; the program's name
            // and path are quieter.
            let (color, bold) = match (prompt, index) {
                (true, 0) => (theme::text(), true),
                (true, _) if line.starts_with("Name: ") || line.starts_with("Path: ") => (theme::text_dim(), false),
                _ => (theme::text(), false),
            };
            p.utext(r.left + 16, y, line, color, bold);
            y += 15;
        }
        if prompt {
            // The accent bar of a security question.
            p.fill(Rect::new(r.left + 3, r.top + 3 + CAPTION, r.left + 6, r.bottom - 3), theme::accent());
        }
        if let DialogKind::Run(run) = &dialog.kind {
            let rect = Self::dialog_edit_rect(dialog);
            p.umnemonic(r.left + 16, rect.top + 4, "&Open:", theme::text());
            paint_edit_box(p, rect, &run.edit, false);
        }
        if let DialogKind::Extract { edit, .. } | DialogKind::SaveAs { edit, .. } = &dialog.kind {
            paint_edit_box(p, Self::dialog_edit_rect(dialog), edit, false);
        }
        if let DialogKind::ChooseUrl(chooser) = &dialog.kind {
            self.paint_url_chooser(p, dialog, chooser);
        }
        if let DialogKind::Conflict(ask) = &dialog.kind {
            let (left, top, right) = Self::chooser_area(dialog);
            ask.paint(p, left, top, right);
        }
        for (index, (button, rect)) in Self::dialog_buttons(dialog).into_iter().enumerate() {
            let label = Self::button_label(dialog, button);
            let label = label.as_str();
            // The default button is the accent; the others are quiet (a
            // Continue that waits for choices, greyed).
            let waiting = matches!(&dialog.kind, DialogKind::Conflict(ask) if button == DialogButton::Ok && !ask.can_continue());
            let default = index == 0 && !matches!(&dialog.kind, DialogKind::Conflict(ask) if ask.compare.is_none());
            let (fill, text) = if waiting {
                (theme::raised(), theme::text_disabled())
            } else if default {
                (theme::accent_strong(), 0xFFFFFF)
            } else {
                (theme::raised(), theme::text())
            };
            if default && !waiting {
                theme::rounded(p, rect, 4, fill);
            } else {
                theme::rounded_box(p, rect, 4, fill, theme::border());
            }
            let width = glyphs::mnemonic_width(label);
            let mut x = rect.left + (rect.width() - width) / 2;
            if matches!(&dialog.kind, DialogKind::Confirm(Confirmed::Elevate(..))) && button == DialogButton::Yes {
                icons::draw(p, &icons::builtin(Builtin::Shield), rect.left + 8, rect.top + (rect.height() - 16) / 2, 16, false);
                x = rect.left + 28 + (rect.width() - 28 - 6 - width) / 2;
            }
            p.umnemonic(x, rect.top + 5, label, text);
        }
        // The Run dialog's suggestions, over what is under its box.
        if let DialogKind::Run(run) = &dialog.kind {
            let rows = Self::run_list_rects(dialog);
            if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                let frame = Rect::new(first.left, first.top - 1, first.right, last.bottom + 1);
                theme::rounded_box(p, frame, 3, theme::raised(), theme::border());
                for (index, (row, text)) in rows.iter().zip(&run.list).enumerate() {
                    if run.picked == Some(index) {
                        p.fill(row.inflate(-1, 0), theme::selection());
                    }
                    with_clip(p, row.inflate(-2, 0), |p| {
                        p.utext(row.left + 5, row.top + 2, text, theme::text(), false);
                    });
                }
            }
        }
    }
}

/// Where a notification-area tooltip goes: a line each, centred on `x`,
/// its bottom 7 pixels (at 100 %) above `top`, on the screen; at the
/// taskbar's scale `s`, its text in `s.text(13)` (#1772).
pub(super) fn tip_rect(tip: &str, x: i32, top: i32, screen: (i32, i32), s: panel::Scale) -> Rect {
    let size = s.text(13);
    let lines: Vec<&str> = tip.split('\n').collect();
    let width = lines.iter().map(|l| glyphs::width_sized(l, false, size)).max().unwrap_or(0) + s.px(16);
    let height = s.px(23) + s.px(16) * (lines.len() as i32 - 1);
    let edge = s.px(2);
    let left = (x - width / 2).clamp(edge, (screen.0 - width - edge).max(edge));
    Rect::sized(left, top - s.px(7) - height, width, height)
}
