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
    /// who can lock the computer or log off); `focus`: the button with the
    /// keyboard focus (an index into its buttons; Cancel at first).
    Options { sleep: bool, user: bool, focus: usize },
    /// The session ends: programs are being closed.
    Ending { ending: Ending, programs: usize },
    /// Programs hold it up; `focus` as the security screen's.
    Blocked { ending: Ending, programs: Vec<(String, Holding)>, focus: usize },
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
    /// The security screen, its Cancel the default button (Enter on it
    /// closes the screen).
    pub fn options(sleep: bool, user: bool) -> Self {
        Screen::Options { sleep, user, focus: 0 }.on_cancel()
    }

    /// The screen of programs that hold the session up, its Cancel the
    /// default button. It comes up over a program's own question, maybe as
    /// the user presses Enter on that: the key must not end the program and
    /// lose what it was about to save (#3038).
    pub fn blocked(ending: Ending, programs: Vec<(String, Holding)>) -> Self {
        Screen::Blocked { ending, programs, focus: 0 }.on_cancel()
    }

    /// With the focus on the last button, Cancel.
    fn on_cancel(mut self) -> Self {
        let cancel = self.buttons().len() - 1;
        if let Screen::Options { focus, .. } | Screen::Blocked { focus, .. } = &mut self {
            *focus = cancel;
        }
        self
    }

    /// The button with the keyboard focus, if the screen has one.
    pub fn focused(&self) -> Option<usize> {
        match self {
            Screen::Options { focus, .. } | Screen::Blocked { focus, .. } => Some(*focus),
            Screen::Ending { .. } => None,
        }
    }

    /// The buttons and what each chooses, top to bottom.
    fn buttons(&self) -> Vec<(&'static str, Choice)> {
        match self {
            Screen::Options { sleep, user, .. } => {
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

    pub fn key(&mut self, key: Key, mods: Mods) -> Choice {
        let count = self.buttons().len();
        if let Screen::Options { focus, .. } | Screen::Blocked { focus, .. } = self {
            // Tab and the arrows move the focus round the buttons; Enter
            // and Space press the one that has it.
            let step = match key {
                Key::Tab if mods.shift => Some(count - 1),
                Key::Tab | Key::Down | Key::Right => Some(1),
                Key::Up | Key::Left => Some(count - 1),
                _ => None,
            };
            if let Some(step) = step {
                *focus = (*focus + step) % count;
                return Choice::Redraw;
            }
            if matches!(key, Key::Enter | Key::Char(' ')) {
                let at = *focus;
                return self.buttons().get(at).map_or(Choice::Nothing, |b| b.1);
            }
        }
        match (&*self, key) {
            (Screen::Ending { .. }, _) => Choice::Nothing,
            (_, Key::Escape) => Choice::Cancel,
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
            // The keyboard's button: the shell's focus ring round it.
            if self.focused() == Some(index) {
                theme::outline(p, rect.inflate(s.px(2), s.px(2)), theme::accent());
            }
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
        let mut screen = Screen::options(true, true);
        let (_, rects) = screen.layout((1024, 768));
        let labels: Vec<_> = screen.buttons().into_iter().map(|(l, _)| l).collect();
        assert_eq!(labels, ["Lock", "Log off", "Sleep", "Restart", "Shut down", "Cancel"]);
        let shut = rects[4];
        assert_eq!(screen.click(shut.left + 2, shut.top + 2, (1024, 768)), Choice::ShutDown);
        assert_eq!(screen.click(0, 0, (1024, 768)), Choice::Nothing);
        assert_eq!(screen.key(Key::Escape, Mods::default()), Choice::Cancel);
        assert_eq!(screen.key(Key::Char('r'), Mods::default()), Choice::Restart);
        // Without S3 there is no Sleep.
        let mut screen = Screen::options(false, true);
        assert!(!screen.buttons().iter().any(|(_, c)| *c == Choice::Sleep));
        assert_eq!(screen.key(Key::Char('s'), Mods::default()), Choice::Nothing);
        // No one logged on: nothing to lock.
        let mut screen = Screen::options(false, false);
        assert_eq!(screen.buttons()[0].0, "Restart");
        assert_eq!(screen.key(Key::Char('l'), Mods::default()), Choice::Nothing);
    }

    /// The security screen's keyboard focus: Cancel at first, so Enter
    /// (and Space) closes the screen; Tab and Down / Right move it to the
    /// next button, Shift+Tab and Up / Left to the one before, round the
    /// ends; Enter then presses the focused button.
    #[test]
    fn the_security_screen_has_a_focused_button_the_keys_move_and_press() {
        let none = Mods::default();
        let shift = Mods { shift: true, ..Mods::default() };
        let mut screen = Screen::options(true, true);
        assert_eq!(screen.focused(), Some(5), "Cancel");
        assert_eq!(screen.clone().key(Key::Enter, none), Choice::Cancel);
        assert_eq!(screen.clone().key(Key::Char(' '), none), Choice::Cancel);
        assert_eq!(screen.key(Key::Tab, none), Choice::Redraw);
        assert_eq!(screen.focused(), Some(0), "round to Lock");
        assert_eq!(screen.clone().key(Key::Enter, none), Choice::Lock);
        assert_eq!(screen.key(Key::Down, none), Choice::Redraw);
        assert_eq!(screen.key(Key::Right, none), Choice::Redraw);
        assert_eq!(screen.focused(), Some(2));
        assert_eq!(screen.clone().key(Key::Char(' '), none), Choice::Sleep);
        assert_eq!(screen.key(Key::Tab, shift), Choice::Redraw);
        assert_eq!(screen.key(Key::Up, none), Choice::Redraw);
        assert_eq!(screen.key(Key::Left, none), Choice::Redraw);
        assert_eq!(screen.focused(), Some(5), "round back to Cancel");
        // Without a user and Sleep: three buttons, Cancel the third.
        let mut screen = Screen::options(false, false);
        assert_eq!(screen.focused(), Some(2));
        screen.key(Key::Up, none);
        assert_eq!(screen.key(Key::Enter, none), Choice::ShutDown);
        // The letters still choose whatever has the focus.
        assert_eq!(screen.key(Key::Char('r'), none), Choice::Restart);
        // The screen shown while programs close has no focus to move.
        let mut ending = Screen::Ending { ending: Ending::LogOff, programs: 1 };
        assert_eq!((ending.focused(), ending.key(Key::Tab, none)), (None, Choice::Nothing));
    }

    /// #3038: the screen came up over a program's "Save changes?" as the
    /// user pressed Enter on it, and Enter was "Shut down anyway".
    #[test]
    fn a_key_meant_for_the_programs_question_does_not_end_the_program() {
        let none = Mods::default();
        let mut screen = Screen::blocked(Ending::ShutDown, vec![("Editor".into(), Holding::NotResponding)]);
        for key in [Key::Enter, Key::Char(' '), Key::Escape] {
            assert_eq!(screen.key(key, none), Choice::Cancel, "{key:?}");
        }
        for letter in "ynsadu".chars() {
            assert_eq!(screen.key(Key::Char(letter), none), Choice::Nothing, "{letter}");
        }
        // To end it the user goes to that button first.
        assert_eq!(screen.key(Key::Up, none), Choice::Redraw);
        assert_eq!(screen.key(Key::Enter, none), Choice::Force);
    }

    /// The focus ring: drawn round the focused button only, in the
    /// shell's accent, outside the button.
    #[test]
    fn the_focused_button_is_drawn_with_a_ring_round_it() {
        use crate::win32::gfx::{Region, Surface};
        crate::win32::dpi::set_shell_dpi(96);
        let size = (800, 600);
        let mut screen = Screen::options(false, true);
        let (_, rects) = screen.layout(size);
        let ring_at = |screen: &Screen, rect: Rect| {
            let mut surface = Surface::new(size.0, size.1, 24);
            let mut p = Painter { clip: Region::from_rect(Rect::sized(0, 0, size.0, size.1)), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
            screen.paint(&mut p, size);
            surface.get(rect.left - 2, rect.top + rect.height() / 2)
        };
        let cancel = *rects.last().unwrap();
        assert_eq!(ring_at(&screen, cancel), Some(theme::accent()), "Cancel's ring");
        assert_ne!(ring_at(&screen, rects[0]), Some(theme::accent()), "none round Lock");
        screen.key(Key::Tab, Mods::default());
        assert_eq!(ring_at(&screen, rects[0]), Some(theme::accent()), "the ring moved to Lock");
        assert_ne!(ring_at(&screen, cancel), Some(theme::accent()));
    }

    #[test]
    fn the_screens_are_laid_out_at_the_shells_scale_and_clicked_where_drawn() {
        use crate::win32::dpi;
        let size = (1920, 1080);
        let screen = Screen::options(true, true);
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
        let screen = Screen::blocked(Ending::Restart, vec![("Notepad".into(), Holding::Refused), ("Hung".into(), Holding::NotResponding)]);
        let (title, lines) = screen.lines();
        assert_eq!(title, "Programs are still running");
        assert!(lines[0].contains("These 2 programs"));
        assert!(lines[1].contains("Notepad") && lines[2].contains("not responding"));
        let (_, rects) = screen.layout((800, 600));
        assert_eq!(screen.click(rects[0].left + 1, rects[0].top + 1, (800, 600)), Choice::Force);
        assert_eq!(screen.click(rects[1].left + 1, rects[1].top + 1, (800, 600)), Choice::Cancel);
        assert_eq!(screen.buttons()[0].0, "Restart anyway");
        // While programs close, nothing to press.
        let mut ending = Screen::Ending { ending: Ending::ShutDown, programs: 2 };
        assert_eq!(ending.key(Key::Escape, Mods::default()), Choice::Nothing);
        assert_eq!(ending.lines().0, "Shutting down...");
    }
}
