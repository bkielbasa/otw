//! The screens of the computer's power and security: Ctrl+Alt+Del's
//! (lock, log off, sleep, restart, shut down), the one shown while the
//! session ends ("Shutting down..."), and the one that names the programs
//! still running that hold it up, with "Shut down anyway" and "Cancel".
//! Like the log-on screen they cover everything; the logic is plain (keys
//! and clicks in, a [`Choice`] out).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::shell::glyphs::{self, Draw};

use super::panel::Scale;
use super::{Key, Mods};
use crate::win32::gfx::Rect;
use crate::win32::theme;
use crate::win32::user::Painter;

/// What ends the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    ShutDown,
    Restart,
    LogOff,
}

impl Ending {
    fn doing(self) -> &'static str {
        match self {
            Ending::ShutDown => "Shutting down...",
            Ending::Restart => "Restarting...",
            Ending::LogOff => "Logging off...",
        }
    }

    fn anyway(self) -> &'static str {
        match self {
            Ending::ShutDown => "Shut down anyway",
            Ending::Restart => "Restart anyway",
            Ending::LogOff => "Log off anyway",
        }
    }
}

/// Why a program holds the session up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holding {
    /// It answered WM_QUERYENDSESSION with FALSE (unsaved work, say).
    Refused,
    /// It did not answer in time.
    NotResponding,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Ctrl+Alt+Del: what the user can do (`user`: someone is logged on,
    /// who can lock the computer or log off).
    Options { sleep: bool, user: bool },
    /// The session ends: programs are being closed.
    Ending { ending: Ending, programs: usize },
    /// Programs hold it up.
    Blocked { ending: Ending, programs: Vec<(String, Holding)> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Nothing,
    Redraw,
    Lock,
    LogOff,
    Sleep,
    Restart,
    ShutDown,
    /// Close the screen (back to the desktop; for Blocked, the session
    /// goes on and the programs are told so).
    Cancel,
    /// End the programs that hold it up.
    Force,
}

const CARD_WIDTH: i32 = 380;
const BUTTON_HEIGHT: i32 = 30;

impl Screen {
    /// The buttons and what each chooses, top to bottom.
    fn buttons(&self) -> Vec<(&'static str, Choice)> {
        match self {
            Screen::Options { sleep, user } => {
                let mut list = if *user { vec![("Lock", Choice::Lock), ("Log off", Choice::LogOff)] } else { Vec::new() };
                if *sleep {
                    list.push(("Sleep", Choice::Sleep));
                }
                list.extend([("Restart", Choice::Restart), ("Shut down", Choice::ShutDown), ("Cancel", Choice::Cancel)]);
                list
            }
            Screen::Ending { .. } => Vec::new(),
            Screen::Blocked { ending, .. } => vec![(ending.anyway(), Choice::Force), ("Cancel", Choice::Cancel)],
        }
    }

    fn lines(&self) -> (String, Vec<String>) {
        match self {
            Screen::Options { .. } => ("OTW Security".into(), vec!["What do you want to do?".into()]),
            Screen::Ending { ending, programs } => {
                let note = match programs {
                    0 => String::new(),
                    1 => "Closing 1 program.".into(),
                    n => format!("Closing {n} programs."),
                };
                (ending.doing().into(), vec![note])
            }
            Screen::Blocked { programs, .. } => {
                let mut lines = vec![if programs.len() == 1 { "This program is still running:".into() } else { format!("These {} programs are still running:", programs.len()) }];
                for (name, why) in programs.iter().take(8) {
                    lines.push(match why {
                        Holding::Refused => format!("  {name}: it is preventing this (unsaved work?)"),
                        Holding::NotResponding => format!("  {name}: not responding"),
                    });
                }
                if programs.len() > 8 {
                    lines.push(format!("  and {} more", programs.len() - 8));
                }
                lines.push("Go back to save your work, or end them now.".into());
                (String::from("Programs are still running"), lines)
            }
        }
    }

    /// The scale it is drawn at: the shell's (#1772).
    pub fn scale(&self) -> Scale {
        Scale::shell()
    }

    /// Where things are: the card, and each button.
    pub fn layout(&self, screen: (i32, i32)) -> (Rect, Vec<Rect>) {
        let s = self.scale();
        let (_, lines) = self.lines();
        let buttons = self.buttons();
        let text = s.px(24 + 26) + lines.len() as i32 * s.px(16) + s.px(16);
        let height = text + buttons.len() as i32 * s.px(BUTTON_HEIGHT + 6) + s.px(18);
        let card_width = s.px(CARD_WIDTH);
        let card = Rect::sized((screen.0 - card_width) / 2, ((screen.1 - height) / 2).max(0), card_width, height);
        let mut y = card.top + text;
        let rects = buttons
            .iter()
            .map(|_| {
                let r = Rect::sized(card.left + s.px(24), y, card_width - s.px(48), s.px(BUTTON_HEIGHT));
                y += s.px(BUTTON_HEIGHT + 6);
                r
            })
            .collect();
        (card, rects)
    }

    pub fn click(&self, x: i32, y: i32, screen: (i32, i32)) -> Choice {
        let (_, rects) = self.layout(screen);
        match rects.iter().position(|r| r.contains(x, y)) {
            Some(index) => self.buttons()[index].1,
            None => Choice::Nothing,
        }
    }

    pub fn key(&self, key: Key, _mods: Mods) -> Choice {
        match (self, key) {
            (Screen::Ending { .. }, _) => Choice::Nothing,
            (_, Key::Escape) => Choice::Cancel,
            (Screen::Blocked { .. }, Key::Enter) => Choice::Force,
            (Screen::Options { user: true, .. }, Key::Char('l' | 'L')) => Choice::Lock,
            (Screen::Options { user: true, .. }, Key::Char('o' | 'O')) => Choice::LogOff,
            (Screen::Options { .. }, Key::Char('r' | 'R')) => Choice::Restart,
            (Screen::Options { .. }, Key::Char('u' | 'U')) => Choice::ShutDown,
            (Screen::Options { sleep: true, .. }, Key::Char('s' | 'S')) => Choice::Sleep,
            _ => Choice::Nothing,
        }
    }

    pub fn paint(&self, p: &mut Painter<'_>, screen: (i32, i32)) {
        for y in 0..screen.1 {
            p.hline(0, screen.0, y, theme::desktop_shade(y, screen.1.max(1)));
        }
        let (card, rects) = self.layout(screen);
        let s = self.scale();
        let size = s.text(13);
        theme::rounded_box(p, card, s.px(8), theme::surface(), theme::border());
        let (title, lines) = self.lines();
        p.utext_sized(card.left + s.px(24), card.top + s.px(24), &title, theme::text(), true, size);
        for (i, line) in lines.iter().enumerate() {
            p.utext_sized(card.left + s.px(24), card.top + s.px(24 + 26) + i as i32 * s.px(16), line, theme::text_dim(), false, size);
        }
        for (index, ((label, choice), rect)) in self.buttons().iter().zip(&rects).enumerate() {
            let strong = matches!(choice, Choice::Force | Choice::ShutDown) || (index == 0 && matches!(self, Screen::Blocked { .. }));
            if strong {
                theme::rounded(p, *rect, s.px(4), theme::accent_strong());
            } else {
                theme::rounded_box(p, *rect, s.px(4), theme::raised(), theme::border());
            }
            p.utext_sized(rect.left + (rect.width() - glyphs::width_sized(label, false, size)) / 2, rect.top + s.px(8), label, if strong { 0xFFFFFF } else { theme::text() }, false, size);
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn options_buttons_and_keys() {
        let screen = Screen::Options { sleep: true, user: true };
        let (_, rects) = screen.layout((1024, 768));
        let labels: Vec<_> = screen.buttons().into_iter().map(|(l, _)| l).collect();
        assert_eq!(labels, ["Lock", "Log off", "Sleep", "Restart", "Shut down", "Cancel"]);
        let shut = rects[4];
        assert_eq!(screen.click(shut.left + 2, shut.top + 2, (1024, 768)), Choice::ShutDown);
        assert_eq!(screen.click(0, 0, (1024, 768)), Choice::Nothing);
        assert_eq!(screen.key(Key::Escape, Mods::default()), Choice::Cancel);
        assert_eq!(screen.key(Key::Char('r'), Mods::default()), Choice::Restart);
        // Without S3 there is no Sleep.
        let screen = Screen::Options { sleep: false, user: true };
        assert!(!screen.buttons().iter().any(|(_, c)| *c == Choice::Sleep));
        assert_eq!(screen.key(Key::Char('s'), Mods::default()), Choice::Nothing);
        // No one logged on: nothing to lock.
        let screen = Screen::Options { sleep: false, user: false };
        assert_eq!(screen.buttons()[0].0, "Restart");
        assert_eq!(screen.key(Key::Char('l'), Mods::default()), Choice::Nothing);
    }

    #[test]
    fn the_screens_are_laid_out_at_the_shells_scale_and_clicked_where_drawn() {
        use crate::win32::dpi;
        let size = (1920, 1080);
        let screen = Screen::Options { sleep: true, user: true };
        dpi::set_shell_dpi(96);
        assert_eq!(screen.layout(size).0.width(), CARD_WIDTH);
        for (dpi, percent) in [(120, 125), (144, 150)] {
            dpi::set_shell_dpi(dpi);
            let (card, rects) = screen.layout(size);
            assert_eq!(card.width(), CARD_WIDTH * percent / 100);
            assert!(card.top >= 0 && card.bottom <= size.1);
            for r in &rects {
                assert_eq!(r.height(), dpi::scale(BUTTON_HEIGHT, dpi));
                assert_eq!(r.intersect(&card), *r);
            }
            let shut = rects[4];
            assert_eq!(screen.click(shut.right - 1, shut.bottom - 1, size), Choice::ShutDown, "{percent} %");
        }
        dpi::set_shell_dpi(96);
    }

    #[test]
    fn blocked_names_the_programs() {
        let screen = Screen::Blocked { ending: Ending::Restart, programs: vec![("Notepad".into(), Holding::Refused), ("Hung".into(), Holding::NotResponding)] };
        let (title, lines) = screen.lines();
        assert_eq!(title, "Programs are still running");
        assert!(lines[0].contains("These 2 programs"));
        assert!(lines[1].contains("Notepad") && lines[2].contains("not responding"));
        let (_, rects) = screen.layout((800, 600));
        assert_eq!(screen.click(rects[0].left + 1, rects[0].top + 1, (800, 600)), Choice::Force);
        assert_eq!(screen.click(rects[1].left + 1, rects[1].top + 1, (800, 600)), Choice::Cancel);
        assert_eq!(screen.buttons()[0].0, "Restart anyway");
        assert_eq!(screen.key(Key::Enter, Mods::default()), Choice::Force);
        // While programs close, nothing to press.
        let ending = Screen::Ending { ending: Ending::ShutDown, programs: 2 };
        assert_eq!(ending.key(Key::Escape, Mods::default()), Choice::Nothing);
        assert_eq!(ending.lines().0, "Shutting down...");
    }
}
