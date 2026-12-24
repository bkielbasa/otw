//! The Repositories page: painting what [`App::repos_view`] describes,
//! and its keys (the Add form's fields take typing).

use super::{clipboard_text, kind_color, shift_down, Canvas, Gui, Target};
use crate::gdi::Align;
use app_center::ui::app::{Action, App, Effect, Notice, Page};
use app_center::ui::geom::Rect;
use app_center::ui::layout;
use app_center::ui::repos::{form_rects, RepoRowView};
use app_center::ui::theme::{self as t, Font};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F5, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

impl Gui {
    /// Keys on the Repositories page; None for keys it leaves to the rest
    /// of the window.
    pub(super) fn repos_key(&mut self, vk: u16, ctrl: bool) -> Option<Vec<Effect>> {
        if self.app.repos.focused_field().is_some() {
            let hwnd = self.hwnd;
            let edited = match vk {
                VK_BACK | VK_DELETE | VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
                    let input = self.app.repos.field_input()?;
                    match vk {
                        VK_BACK if ctrl => input.delete_word_back(),
                        VK_BACK => input.backspace(),
                        VK_DELETE => input.delete(),
                        VK_LEFT if ctrl => input.word_left(),
                        VK_LEFT => input.left(),
                        VK_RIGHT if ctrl => input.word_right(),
                        VK_RIGHT => input.right(),
                        VK_HOME => input.home(),
                        _ => input.end(),
                    };
                    true
                }
                // Ctrl+V
                0x56 if ctrl => {
                    if let Some(text) = clipboard_text(hwnd) {
                        self.app.repos.type_text(text.trim());
                    }
                    true
                }
                // Enter in a field is Add.
                VK_RETURN => return Some(self.app.action(&Action::RepoAdd)),
                // Space is typed (WM_CHAR).
                VK_SPACE => return Some(Vec::new()),
                _ => false,
            };
            if edited {
                self.restart_caret();
                return Some(Vec::new());
            }
        }
        let app = &mut self.app;
        let fx = match vk {
            VK_TAB => {
                app.repos.focus_next(!shift_down());
                self.reveal_focus = true;
                Vec::new()
            }
            VK_UP | VK_DOWN => {
                app.repos.focus_next(vk == VK_DOWN);
                self.reveal_focus = true;
                Vec::new()
            }
            VK_RETURN | VK_SPACE => {
                self.reveal_focus = true;
                app.activate_focus()
            }
            VK_PRIOR | VK_NEXT => {
                let page = app.repos.scroll.viewport.max(1);
                app.repos.scroll.scroll_by(if vk == VK_PRIOR { -page } else { page });
                Vec::new()
            }
            VK_HOME if ctrl => {
                app.repos.scroll.scroll_to(0);
                Vec::new()
            }
            VK_END if ctrl => {
                app.repos.scroll.scroll_to(i32::MAX);
                Vec::new()
            }
            VK_F5 => app.action(&Action::RepoRefresh),
            VK_ESCAPE => {
                if app.repos.escape() {
                    Vec::new()
                } else {
                    app.show_page(Page::Discover)
                }
            }
            _ => return None,
        };
        Some(fx)
    }
}

impl Canvas<'_, '_> {
    /// The Repositories page.
    pub(super) fn repos_page(&mut self, app: &mut App, caret_on: bool) {
        let l = self.l;
        let p = self.p;
        self.clip = l.page;
        let v = app.repos_view();
        let c = l.page_content;
        let (x, w) = (c.left, c.width());
        let top = l.page.top + 28 - app.repos.scroll.offset;
        let mut y = top;

        p.text(x, y, &v.title, Font::Title, t::TEXT);
        y += p.line_height(Font::Title) + 4;
        for line in self.wrap(&v.intro, w, Font::Body, 3) {
            p.text(x, y, &line, Font::Body, t::TEXT_MUTED);
            y += p.line_height(Font::Body);
        }
        y += 16;
        for (kind, title, detail) in [
            v.damaged.as_ref().map(|d| (app_center::ui::app::Kind::Warning, "The list was not read", d.clone())),
            v.message.as_ref().map(|(k, m)| (*k, "", m.clone())),
        ]
        .into_iter()
        .flatten()
        {
            let n = Notice {
                kind,
                title: if title.is_empty() { detail.clone() } else { title.into() },
                detail: if title.is_empty() { String::new() } else { detail },
            };
            y = self.notice_card(x, y, w, &n) + 14;
        }
        let widths: Vec<i32> = v.buttons.iter().map(|b| p.text_width(&b.label, Font::Button)).collect();
        let rects = layout::button_row(x, y, x + w, &widths);
        for (r, b) in rects.iter().zip(&v.buttons) {
            self.button(*r, b);
        }
        y = rects.last().map_or(y, |r| r.bottom) + 18;

        if let Some(cv) = &v.confirm {
            let lines = self.wrap(&cv.text, w - 48, Font::Body, 6);
            let body_h = p.line_height(Font::Body);
            let fp_h = if cv.fingerprint.is_some() { 2 * body_h + 10 } else { 0 };
            let h = 24 + p.line_height(Font::Strong) + 8 + lines.len() as i32 * body_h + fp_h + 18 + layout::BUTTON_HEIGHT + 24;
            let card = Rect::xywh(x, y, w, h);
            p.round_rect(card, 12, t::SURFACE, Some(t::ACCENT));
            let mut cy = y + 24;
            p.text(x + 24, cy, &cv.title, Font::Strong, t::TEXT);
            cy += p.line_height(Font::Strong) + 8;
            cy += p.lines(x + 24, cy, &lines, Font::Body, t::TEXT);
            if let Some(fp) = &cv.fingerprint {
                cy += 10;
                for line in fp {
                    p.text(x + 24, cy, line, Font::Strong, t::TEXT);
                    cy += body_h;
                }
            }
            cy += 18;
            let widths: Vec<i32> = cv.buttons.iter().map(|b| p.text_width(&b.label, Font::Button)).collect();
            for (r, b) in layout::button_row(x + 24, cy, x + w - 24, &widths).iter().zip(&cv.buttons) {
                self.button(*r, b);
            }
            y = card.bottom + 18;
        }

        for r in &v.rows {
            y = self.repo_row(x, y, w, r) + 12;
        }

        if let Some(fv) = &v.form {
            let label_h = p.line_height(Font::Small);
            let body_h = p.line_height(Font::Body);
            let inner = Rect::new(x + 24, y + 24, x + w - 24, y + 24);
            let title_h = p.line_height(Font::Strong) + 10;
            let fields = form_rects(inner.left, inner.top + title_h, inner.width(), label_h);
            let fields_bottom = fields.last().map_or(inner.top, |(_, r)| r.bottom);
            let said = fv.said.as_ref().map(|s| self.wrap(s, inner.width(), Font::Small, 3)).unwrap_or_default();
            let error = fv.error.as_ref().map(|s| self.wrap(s, inner.width(), Font::Small, 3)).unwrap_or_default();
            let fp_h = if fv.fingerprint.is_some() { label_h + 2 * body_h + 8 } else { 0 };
            let h = fields_bottom - y
                + 12
                + said.len() as i32 * label_h
                + fp_h
                + error.len() as i32 * label_h
                + 18
                + layout::BUTTON_HEIGHT
                + 24;
            let card = Rect::xywh(x, y, w, h);
            p.round_rect(card, 12, t::SURFACE, Some(t::BORDER));
            p.text(inner.left, inner.top, "Add a repository", Font::Strong, t::TEXT);
            for ((field, r), f) in fields.iter().zip(&fv.fields) {
                debug_assert_eq!(*field, f.field);
                p.text(r.left, r.top - label_h - 4, f.label, Font::Small, t::TEXT_MUTED);
                p.round_rect(*r, 8, t::RAISED, Some(if f.focused { t::ACCENT } else { t::BORDER }));
                let text_area = r.inset(12, 0);
                // The end of a long text shows (the key's digits).
                let mut shown = f.text.clone();
                while p.text_width(&shown, Font::Body) > text_area.width() - 4 && !shown.is_empty() {
                    shown.remove(0);
                }
                p.text_in(text_area, &shown, Font::Body, t::TEXT, Align::Left);
                if f.focused && caret_on {
                    let cx = text_area.left + p.text_width(&shown, Font::Body) + 1;
                    p.fill(Rect::new(cx, r.top + 8, cx + 2, r.bottom - 8), t::TEXT);
                }
                if f.focused {
                    self.focus_rect = Some(*r);
                }
                self.hits.add(r.intersect(&self.clip), Target::Button(Action::RepoField(f.field)));
            }
            let mut cy = fields_bottom + 12;
            cy += p.lines(inner.left, cy, &said, Font::Small, t::TEXT_MUTED);
            if let Some(fp) = &fv.fingerprint {
                p.text(inner.left, cy, "Key fingerprint", Font::Small, t::TEXT_MUTED);
                cy += label_h + 4;
                for line in fp {
                    p.text(inner.left, cy, line, Font::Strong, t::TEXT);
                    cy += body_h;
                }
                cy += 4;
            }
            cy += p.lines(inner.left, cy, &error, Font::Small, t::DANGER);
            cy += 18;
            let widths: Vec<i32> = fv.buttons.iter().map(|b| p.text_width(&b.label, Font::Button)).collect();
            for (r, b) in layout::button_row(inner.left, cy, inner.right, &widths).iter().zip(&fv.buttons) {
                self.button(*r, b);
            }
            y = card.bottom + 18;
        }

        let height = y - top + 28;
        self.clip = l.client;
        let s = &mut app.repos.scroll;
        s.set_viewport(l.page.height());
        s.set_content(height);
        let s = *s;
        self.scrollbar(&s, l.page_scrollbar, Target::PageTrack, Target::PageThumb);
    }

    /// One repository's card; returns its bottom.
    fn repo_row(&mut self, x: i32, y: i32, w: i32, r: &RepoRowView) -> i32 {
        let p = self.p;
        const PAD: i32 = 18;
        let (strong_h, small_h) = (p.line_height(Font::Strong), p.line_height(Font::Small));
        let mut buttons = vec![&r.switch];
        buttons.extend(r.remove.as_ref());
        let bw: Vec<i32> = buttons
            .iter()
            .map(|b| (p.text_width(&b.label, Font::Button) + 2 * layout::BUTTON_PADDING).max(110))
            .collect();
        let buttons_w: i32 = bw.iter().sum::<i32>() + layout::BUTTON_GAP * (bw.len() as i32 - 1);
        let text_w = (w - 2 * PAD - buttons_w - 16).max(80);
        let note = r.note.as_ref().map(|n| self.wrap(n, text_w, Font::Small, 3)).unwrap_or_default();
        let last = self.wrap(&r.last, text_w, Font::Small, 4);
        let h = (PAD + strong_h + 2 + small_h + (note.len() + last.len()) as i32 * small_h + 6 + PAD)
            .max(2 * PAD + layout::BUTTON_HEIGHT);
        let card = Rect::xywh(x, y, w, h);
        let fill = if r.enabled { t::SURFACE } else { t::mix(t::SURFACE, t::BACKGROUND, 128) };
        p.round_rect(card, 12, fill, Some(t::BORDER));
        let tx = x + PAD;
        let mut cy = y + PAD;
        p.ellipse(
            Rect::xywh(tx, cy + strong_h / 2 - 4, 8, 8),
            if !r.enabled {
                t::TEXT_FAINT
            } else if r.failed {
                kind_color(app_center::ui::app::Kind::Error)
            } else {
                kind_color(app_center::ui::app::Kind::Success)
            },
        );
        p.text_in(Rect::new(tx + 16, cy, tx + text_w, cy + strong_h), &r.name, Font::Strong, t::TEXT, Align::Left);
        cy += strong_h + 2;
        p.text_in(Rect::new(tx + 16, cy, tx + text_w, cy + small_h), &r.address, Font::Small, t::TEXT_MUTED, Align::Left);
        cy += small_h;
        cy += p.lines(tx + 16, cy, &note, Font::Small, t::TEXT_MUTED);
        p.lines(tx + 16, cy + 6, &last, Font::Small, if r.failed { t::DANGER } else { t::TEXT });
        let mut bx = x + w - PAD - buttons_w;
        for (b, width) in buttons.iter().zip(&bw) {
            let rect = Rect::xywh(bx, y + (h - layout::BUTTON_HEIGHT) / 2, *width, layout::BUTTON_HEIGHT);
            self.button(rect, b);
            bx += width + layout::BUTTON_GAP;
        }
        card.bottom
    }
}
