//! The Installed page: painting what [`App::installed_view`] describes,
//! and its keys.

use super::{kind_color, shift_down, Canvas, Gui, WHITE};
use crate::gdi::Align;
use app_center::ui::app::{Action, App, Effect, Page};
use app_center::ui::geom::Rect;
use app_center::ui::installed::InstalledRowView;
use app_center::ui::layout;
use app_center::ui::theme::{self as t, Font};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_DOWN, VK_END, VK_ESCAPE, VK_F5, VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SPACE, VK_TAB,
    VK_UP,
};

impl Gui {
    /// Keys on the Installed page; None for keys it leaves to the search
    /// box.
    pub(super) fn installed_key(&mut self, vk: u16, ctrl: bool) -> Option<Vec<Effect>> {
        let app = &mut self.app;
        let fx = match vk {
            VK_TAB => {
                app.installed.focus_next(!shift_down());
                self.reveal_focus = true;
                Vec::new()
            }
            VK_UP | VK_DOWN => {
                app.installed.focus_row(vk == VK_DOWN);
                self.reveal_focus = true;
                Vec::new()
            }
            VK_RETURN | VK_SPACE => {
                self.reveal_focus = true;
                app.activate_focus()
            }
            VK_PRIOR | VK_NEXT => {
                let page = app.installed.scroll.viewport.max(1);
                app.installed
                    .scroll
                    .scroll_by(if vk == VK_PRIOR { -page } else { page });
                Vec::new()
            }
            VK_HOME if ctrl => {
                app.installed.scroll.scroll_to(0);
                Vec::new()
            }
            VK_END if ctrl => {
                app.installed.scroll.scroll_to(i32::MAX);
                Vec::new()
            }
            VK_F5 => app.action(&Action::RefreshInstalled),
            VK_ESCAPE => app.show_page(Page::Discover),
            _ => return None,
        };
        Some(fx)
    }
}

impl Canvas<'_, '_> {
    /// The Installed page.
    pub(super) fn installed_page(&mut self, app: &mut App) {
        let l = self.l;
        let p = self.p;
        self.clip = l.page;
        let v = app.installed_view();
        let c = l.page_content;
        let (x, w) = (c.left, c.width());
        let top = l.page.top + 28 - app.installed.scroll.offset;
        let mut y = top;

        p.text(x, y, &v.title, Font::Title, t::TEXT);
        y += p.line_height(Font::Title) + 4;
        if !v.summary.is_empty() {
            for line in self.wrap(&v.summary, w, Font::Body, 2) {
                p.text(x, y, &line, Font::Body, t::TEXT_MUTED);
                y += p.line_height(Font::Body);
            }
        }
        y += 16;
        if !v.buttons.is_empty() {
            let widths: Vec<i32> = v
                .buttons
                .iter()
                .map(|b| p.text_width(&b.label, Font::Button))
                .collect();
            let rects = layout::button_row(x, y, x + w, &widths);
            for (r, b) in rects.iter().zip(&v.buttons) {
                self.button(*r, b);
            }
            y = rects.last().map_or(y, |r| r.bottom) + 18;
        }
        if let Some(pv) = &v.progress {
            y += self.progress_bar(x, y, w.min(560), pv, true) + 18;
        }
        if let Some(n) = &v.notice {
            y = self.notice_card(x, y, w, n) + 18;
        }
        if let Some((title, detail)) = &v.empty {
            let card = Rect::xywh(x, y, w, 120);
            p.round_rect(card, 12, t::SURFACE, Some(t::BORDER));
            let mut ty = y + 28;
            p.text_in(
                Rect::new(x, ty, x + w, ty + p.line_height(Font::Strong)),
                title,
                Font::Strong,
                t::TEXT,
                Align::Center,
            );
            ty += p.line_height(Font::Strong) + 8;
            for line in self.wrap(detail, w - 80, Font::Body, 2) {
                p.text_in(
                    Rect::new(x, ty, x + w, ty + p.line_height(Font::Body)),
                    &line,
                    Font::Body,
                    t::TEXT_MUTED,
                    Align::Center,
                );
                ty += p.line_height(Font::Body);
            }
            y = card.bottom + 18;
        }
        for r in &v.rows {
            y = self.installed_row(x, y, w, r) + 12;
        }
        let height = y - top + 28;
        self.clip = l.client;
        let s = &mut app.installed.scroll;
        s.set_viewport(l.page.height());
        s.set_content(height);
        let s = *s;
        self.scrollbar(&s, l.page_scrollbar, super::Target::PageTrack, super::Target::PageThumb);
    }

    /// One program on the Installed page; returns the card's bottom.
    fn installed_row(&mut self, x: i32, y: i32, w: i32, r: &InstalledRowView) -> i32 {
        let p = self.p;
        const PAD: i32 = 18;
        const ICON: i32 = 40;
        let tx = x + PAD + ICON + 16;
        let right = x + w - PAD;
        let (strong_h, small_h, body_h) = (
            p.line_height(Font::Strong),
            p.line_height(Font::Small),
            p.line_height(Font::Body),
        );
        let full_w = right - tx;
        let widths: Vec<i32> = r
            .buttons
            .iter()
            .map(|b| p.text_width(&b.label, Font::Button))
            .collect();
        // Idle rows have their one button on the right of the name.
        let side_button = r.note.is_none() && r.status.is_none() && r.buttons.len() == 1;
        let side_w = if side_button {
            (widths[0] + 2 * layout::BUTTON_PADDING).max(110)
        } else {
            0
        };
        let text_w = (full_w - if side_button { side_w + 16 } else { 0 }).max(60);
        let note = r
            .note
            .as_ref()
            .map(|n| self.wrap(n, full_w, Font::Small, 4))
            .unwrap_or_default();
        let status = r
            .status
            .as_ref()
            .map(|(_, s)| self.wrap(s, full_w - 16, Font::Body, 3))
            .unwrap_or_default();
        let error = r
            .error
            .as_ref()
            .map(|e| self.wrap(&e.detail, full_w, Font::Small, 4))
            .unwrap_or_default();
        let rel_buttons = if side_button {
            Vec::new()
        } else {
            layout::button_row(tx, 0, right, &widths)
        };

        let mut h = PAD + strong_h + 2 + small_h;
        if r.package.is_some() {
            h += 2 + small_h;
        }
        if !note.is_empty() {
            h += 8 + small_h * note.len() as i32;
        }
        if !status.is_empty() {
            h += 10 + body_h * status.len() as i32;
        }
        if r.progress.is_some() {
            h += 6 + 6;
        }
        if !error.is_empty() {
            h += 4 + small_h * error.len() as i32;
        }
        if let Some(last) = rel_buttons.last() {
            h += 14 + last.bottom;
        }
        h += PAD;
        let h = h.max(PAD * 2 + ICON);
        let card = Rect::xywh(x, y, w, h);
        let fill = if r.removed {
            t::mix(t::SURFACE, t::BACKGROUND, 128)
        } else {
            t::SURFACE
        };
        p.round_rect(card, 12, fill, Some(t::BORDER));

        let icon = Rect::xywh(x + PAD, y + PAD, ICON, ICON);
        let drawn = r
            .icon
            .as_ref()
            .filter(|_| !r.removed)
            .and_then(|(file, index)| self.icons.get(file, *index))
            .map(|h| p.icon(icon.left, icon.top, ICON, h))
            .is_some();
        if !drawn {
            let tile = if r.removed {
                t::TEXT_FAINT
            } else {
                t::avatar_color(&r.tile_id)
            };
            p.round_rect(icon, 9, tile, None);
            p.text_in(
                icon,
                &t::avatar_letter(&r.name),
                Font::Strong,
                WHITE,
                Align::Center,
            );
        }
        let text_color = if r.removed { t::TEXT_MUTED } else { t::TEXT };

        let mut cy = y + PAD;
        p.text_in(
            Rect::new(tx, cy, tx + text_w, cy + strong_h),
            &r.name,
            Font::Strong,
            text_color,
            Align::Left,
        );
        cy += strong_h + 2;
        p.text_in(
            Rect::new(tx, cy, tx + text_w, cy + small_h),
            &r.details,
            Font::Small,
            t::TEXT_MUTED,
            Align::Left,
        );
        cy += small_h;
        if let Some(pkg) = &r.package {
            cy += 2;
            p.text_in(
                Rect::new(tx, cy, tx + text_w, cy + small_h),
                pkg,
                Font::Small,
                t::mix(t::TEXT_MUTED, t::ACCENT, 110),
                Align::Left,
            );
            cy += small_h;
        }
        if side_button {
            let b = Rect::xywh(
                right - side_w,
                y + (h - layout::BUTTON_HEIGHT) / 2,
                side_w,
                layout::BUTTON_HEIGHT,
            );
            self.button(b, &r.buttons[0]);
        }
        if !note.is_empty() {
            cy += 8;
            cy += p.lines(tx, cy, &note, Font::Small, t::TEXT);
        }
        if let Some((kind, _)) = &r.status {
            cy += 10;
            p.ellipse(Rect::xywh(tx, cy + body_h / 2 - 4, 8, 8), kind_color(*kind));
            for line in &status {
                p.text_in(
                    Rect::new(tx + 16, cy, right, cy + body_h),
                    line,
                    Font::Body,
                    text_color,
                    Align::Left,
                );
                cy += body_h;
            }
        }
        if let Some(pv) = &r.progress {
            cy += 6;
            cy += self.progress_bar(tx, cy, full_w.min(480), pv, false);
        }
        if !error.is_empty() {
            cy += 4;
            cy += p.lines(tx, cy, &error, Font::Small, t::TEXT_MUTED);
        }
        if !rel_buttons.is_empty() {
            cy += 14;
            for (b_rect, b) in rel_buttons.iter().zip(&r.buttons) {
                self.button(b_rect.offset(0, cy), b);
            }
        }
        card.bottom
    }
}
