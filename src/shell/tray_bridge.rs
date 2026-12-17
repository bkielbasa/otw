//! Between the programs' notification-area icons and the shell (#556):
//! the desktop hands each program's `GuiState` to a [`Bridge`], which
//! gathers their icons into the taskbar ([`Shell::set_tray`]), their
//! balloons into notices and their `NIM_SETFOCUS` into the keyboard's
//! place, and turns what the user does to an icon back into the input
//! for its program (`notifyicon::TrayInput`), naming the program, window
//! and icon it is for. The desktop only takes the programs' locks and
//! wakes the program afterwards.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::notice::{self, Notice};
use super::{Shell, TrayEvent, TrayItem};
use crate::win32::notifyicon::{self, Placed, TrayInput};
use crate::win32::GuiState;

/// A program's icon: which program (the desktop's id for it), its
/// process, and the icon's window and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner {
    pub program: u64,
    pub pid: u32,
    pub hwnd: u32,
    pub id: u32,
}

/// Input for a program's icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub owner: Owner,
    pub input: TrayInput,
    /// Where (screen coordinates): the pointer, or the icon.
    pub at: (i32, i32),
    /// The user acted on the icon (a click, a key, a balloon clicked):
    /// its program may take the foreground for the menu it shows.
    pub user: bool,
    /// It came from the keyboard: the keyboard goes to the program.
    pub keyboard: bool,
}

/// What a shell event on an icon is for its program.
pub fn input_of(event: TrayEvent) -> TrayInput {
    match event {
        TrayEvent::Down(_) | TrayEvent::Up(_) | TrayEvent::DoubleClick(_) | TrayEvent::Move => TrayInput::Mouse(event.message()),
        TrayEvent::KeySelect => TrayInput::KeySelect,
        TrayEvent::ContextKey => TrayInput::ContextKey,
        TrayEvent::PopupOpen => TrayInput::PopupOpen,
        TrayEvent::PopupClose => TrayInput::PopupClose,
    }
}

/// Whether the user acted on the icon (rather than passed over it).
fn by_user(event: TrayEvent) -> bool {
    !matches!(event, TrayEvent::Move | TrayEvent::PopupOpen | TrayEvent::PopupClose)
}

/// What became of a notice, for its program.
pub fn notice_input(event: notice::Event) -> TrayInput {
    match event {
        notice::Event::Shown => TrayInput::BalloonShow,
        notice::Event::Clicked => TrayInput::BalloonClick,
        notice::Event::TimedOut => TrayInput::BalloonTimeout,
        notice::Event::Hidden => TrayInput::BalloonHide,
    }
}

/// The desktop's side of the programs' icons.
#[derive(Debug, Default)]
pub struct Bridge {
    /// The icons as the taskbar shows them, in its order (and the GUID
    /// each was added with, if any).
    owners: Vec<Owner>,
    guids: Vec<Option<[u8; 16]>>,
    /// The notices shown or waiting, by token.
    notices: Vec<(u64, Owner)>,
    next_token: u64,
    /// Each program's `tray_generation` when last gathered.
    seen: Vec<(u64, u64)>,
    /// Being gathered.
    gathering: Option<Gathered>,
}

#[derive(Debug, Default)]
struct Gathered {
    items: Vec<TrayItem>,
    owners: Vec<Owner>,
    guids: Vec<Option<[u8; 16]>>,
    balloons: Vec<(Owner, notifyicon::Balloon, Option<super::icons::Bitmap>)>,
    focus: Option<Owner>,
}

impl Bridge {
    /// Whether the programs' icons are to be gathered again: the
    /// programs (desktop id, `GuiState::tray_generation`) are not as
    /// last time.
    pub fn stale(&self, programs: &[(u64, u64)]) -> bool {
        self.seen != programs
    }

    /// Gathering starts (for these programs, as in [`Bridge::stale`]).
    pub fn begin(&mut self, programs: Vec<(u64, u64)>) {
        self.seen = programs;
        self.gathering = Some(Gathered::default());
    }

    /// A program's icons, and what it asked of the notification area.
    pub fn add(&mut self, program: u64, gui: &mut GuiState, pid: u32) {
        let Some(g) = &mut self.gathering else { return };
        for icon in gui.tray.iter().filter(|t| !t.hidden) {
            g.items.push(TrayItem { icon: gui.small_icon(icon.icon).cloned(), tip: icon.tip.clone(), own_tip: !icon.shell_tip() });
            g.owners.push(Owner { program, pid, hwnd: icon.hwnd, id: icon.id });
            g.guids.push(icon.guid);
        }
        let requests = gui.take_tray_requests();
        for balloon in requests.balloons {
            let image = gui.tray.iter().find(|t| (t.hwnd, t.id) == (balloon.hwnd, balloon.id)).and_then(|t| gui.small_icon(t.icon).cloned());
            g.balloons.push((Owner { program, pid, hwnd: balloon.hwnd, id: balloon.id }, balloon, image));
        }
        if let Some((hwnd, id)) = requests.focus {
            g.focus = Some(Owner { program, pid, hwnd, id });
        }
    }

    /// Gathered: the taskbar shows the icons, notices come and go, the
    /// keyboard goes where a program asked; where the icons are is
    /// published for `Shell_NotifyIconGetRect`.
    pub fn finish(&mut self, shell: &mut Shell) {
        let Some(g) = self.gathering.take() else { return };
        shell.set_tray(g.items);
        self.owners = g.owners;
        self.guids = g.guids;
        // A notice whose icon went goes with it.
        let gone: Vec<u64> = self.notices.iter().filter(|(_, o)| !self.owners.contains(o)).map(|(t, _)| *t).collect();
        for token in gone {
            shell.hide_notice(token);
        }
        for (owner, balloon, image) in g.balloons {
            let shown = self.notices.iter().find(|(_, o)| *o == owner).map(|(t, _)| *t);
            if balloon.text.is_empty() {
                // Taken back.
                if let Some(token) = shown {
                    shell.hide_notice(token);
                }
                continue;
            }
            self.next_token += 1;
            self.notices.push((self.next_token, owner));
            shell.show_notice(Notice::new(self.next_token, &balloon.title, &balloon.text, image));
        }
        if let Some(index) = g.focus.and_then(|f| self.owners.iter().position(|o| *o == f)) {
            shell.focus_program_icon(index);
        }
        self.publish(shell);
    }

    /// Where the icons are, for `Shell_NotifyIconGetRect` (again after
    /// the screen or the taskbar changed).
    pub fn publish(&self, shell: &Shell) {
        let rects = shell.program_icon_rects();
        let placed = self
            .owners
            .iter()
            .zip(&self.guids)
            .zip(rects)
            .map(|((o, guid), rect)| Placed { pid: o.pid, hwnd: o.hwnd, id: o.id, guid: *guid, rect })
            .collect();
        notifyicon::publish(placed);
    }

    /// The icon at `index` (`set_tray`'s order).
    pub fn owner(&self, index: usize) -> Option<Owner> {
        self.owners.get(index).copied()
    }

    /// A click on icon `index` (`PointerOutcome::Tray`) at `at`.
    pub fn click(&self, index: usize, event: TrayEvent, at: (i32, i32)) -> Option<Delivery> {
        Some(Delivery { owner: self.owner(index)?, input: input_of(event), at, user: by_user(event), keyboard: false })
    }

    /// Everything else the shell has for the programs' icons since the
    /// last call: moves, keys, popups, and what became of notices.
    pub fn take(&mut self, shell: &mut Shell) -> Vec<Delivery> {
        let mut out: Vec<Delivery> = shell
            .take_tray_events()
            .into_iter()
            .filter_map(|(index, event, at)| {
                Some(Delivery {
                    owner: self.owner(index)?,
                    input: input_of(event),
                    at,
                    user: by_user(event),
                    keyboard: matches!(event, TrayEvent::KeySelect | TrayEvent::ContextKey),
                })
            })
            .collect();
        for (token, event) in shell.take_notice_events() {
            let Some(owner) = self.notices.iter().find(|(t, _)| *t == token).map(|(_, o)| *o) else { continue };
            if event != notice::Event::Shown {
                self.notices.retain(|(t, _)| *t != token);
            }
            let at = self.owners.iter().position(|o| *o == owner).and_then(|i| shell.program_icon_rects().get(i).map(|r| (r.left + r.width() / 2, r.top + r.height() / 2))).unwrap_or((0, 0));
            out.push(Delivery { owner, input: notice_input(event), at, user: event == notice::Event::Clicked, keyboard: false });
        }
        out
    }
}

