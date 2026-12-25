//! Between the programs' notification-area icons and the shell (#556):
//! the desktop hands each program's `GuiState` to a [`Bridge`], which
//! gathers their icons into the taskbar ([`Shell::set_tray`]), their
//! balloons into notices and their `NIM_SETFOCUS` into the keyboard's
//! place, and turns what the user does to an icon back into the input
//! for its program (`notifyicon::TrayInput`), naming the program, window
//! and icon it is for. The desktop only takes the programs' locks and
//! wakes the program afterwards. A program's WinRT toasts (#584) come
//! with its icons' requests, and what becomes of them goes back the same
//! way ([`ToastDelivery`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::notice;
use super::notifications::{balloon_notice, toast_notice};
use super::{Shell, TrayEvent, TrayItem};
use crate::win32::notifyicon::{self, Placed, TrayInput};
use crate::win32::toasts::{self, Request};
use crate::win32::user::icon_planes::{self, IconPlanes};
use crate::win32::user::icon_shown::Shown;
use crate::win32::{GuiState, SharedState};
use std::sync::Arc;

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

/// What became of a notice, for its program (nothing when it only left
/// the notification centre's list).
pub fn notice_input(event: notice::Event) -> Option<TrayInput> {
    match event {
        notice::Event::Shown => Some(TrayInput::BalloonShow),
        notice::Event::Clicked | notice::Event::Chose(_) => Some(TrayInput::BalloonClick),
        notice::Event::TimedOut | notice::Event::Closed => Some(TrayInput::BalloonTimeout),
        notice::Event::Hidden => Some(TrayInput::BalloonHide),
        notice::Event::Forgotten => None,
    }
}

/// What became of a program's WinRT toast (#584), for the program
/// (`program`: the desktop's id for it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToastDelivery {
    pub program: u64,
    pub pid: u32,
    pub event: toasts::Event,
}

/// A program's toast on the screen or in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShownToast {
    token: u64,
    program: u64,
    pid: u32,
    key: u32,
    app_id: String,
    tag: String,
    group: String,
    launch: String,
    /// Each button's arguments, when it activates the program.
    choices: Vec<Option<String>>,
}

/// What a notice's `event` is for its toast's program (and whether the
/// toast has left the list: nothing more comes of it).
fn toast_event(toast: &ShownToast, event: notice::Event) -> (Option<toasts::Event>, bool) {
    use notice::Event as E;
    let key = toast.key;
    match event {
        E::Clicked => (Some(toasts::Event::Activated(key, toast.launch.clone())), true),
        E::Chose(i) => (toast.choices.get(i as usize).cloned().flatten().map(|args| toasts::Event::Activated(key, args)), true),
        E::TimedOut => (Some(toasts::Event::Dismissed(key, toasts::TIMED_OUT)), false),
        E::Closed => (Some(toasts::Event::Dismissed(key, toasts::USER_CANCELED)), false),
        // Showing raises nothing; taking back was heard already (its
        // program hid it, or a newer one of its tag replaced it, which
        // raises nothing either).
        E::Shown | E::Hidden => (None, false),
        E::Forgotten => (None, true),
    }
}

/// The order the taskbar shows icons `now` (gathered in the desktop's
/// order) in, as indexes into it: those it showed `before` where they
/// were; a new one after its program's others, else last (as
/// `Shell_NotifyIconGetRect` right after `NIM_ADD` expects it, #564), so
/// icons never move about as programs' windows come to the front.
pub fn steady_order(before: &[Owner], now: &[Owner]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..now.len()).filter(|&i| before.contains(&now[i])).collect();
    order.sort_by_key(|&i| before.iter().position(|o| *o == now[i]));
    for i in (0..now.len()).filter(|&i| !before.contains(&now[i])) {
        match order.iter().rposition(|&j| now[j].program == now[i].program) {
            Some(at) => order.insert(at + 1, i),
            None => order.push(i),
        }
    }
    order
}

/// The desktop's side of the programs' icons.
#[derive(Debug, Default)]
pub struct Bridge {
    /// The icons as the taskbar shows them, in its order (and the GUID
    /// each was added with, if any).
    owners: Vec<Owner>,
    guids: Vec<Option<[u8; 16]>>,
    /// The programs' notices, on the screen or in the notification
    /// centre's list, by token (a click there still reaches the program
    /// while its icon is there).
    notices: Vec<(u64, Owner)>,
    next_token: u64,
    /// Each program's `tray_generation` when last gathered.
    seen: Vec<(u64, u64)>,
    /// Being gathered.
    gathering: Option<Gathered>,
    /// The icons as the taskbar shows them (`owners`' order): kept for a
    /// program whose lock was busy when they were gathered (#563).
    items: Vec<TrayItem>,
    /// Programs that are still to hear `TaskbarCreated`: their locks were
    /// busy when the others did.
    unannounced: Vec<u64>,
    /// The programs' toasts (#584), by token, and what became of them for
    /// their programs (a busy program's waits).
    toasts: Vec<ShownToast>,
    toast_out: Vec<ToastDelivery>,
    /// Input for icons whose programs' locks were busy, oldest first:
    /// given to them once they give their locks up (#563).
    owed: Vec<Delivery>,
    /// `notifyicon::sequence()` as gathering started, and the processes
    /// whose locks were busy: their icons added since are not gathered
    /// yet, and keep the places they were given (#564).
    since: u64,
    busy_pids: Vec<u32>,
}

/// How much input waits for busy programs' icons at most.
const OWED: usize = 64;

/// A generation no program has: a program whose icons could not be
/// gathered is gathered again at the next step.
const UNSEEN: u64 = u64::MAX;

#[derive(Debug, Default)]
struct Gathered {
    items: Vec<TrayItem>,
    owners: Vec<Owner>,
    guids: Vec<Option<[u8; 16]>>,
    balloons: Vec<(Owner, String, notifyicon::Balloon, Option<Shown>)>,
    focus: Option<Owner>,
    /// Toasts shown and taken back: (program, pid, its file name, what).
    toasts: Vec<(u64, u32, String, Request)>,
}

impl Bridge {
    /// Whether the programs' icons are to be gathered again: the
    /// programs (desktop id, `GuiState::tray_generation`) are not as
    /// last time.
    pub fn stale(&self, programs: &[(u64, u64)]) -> bool {
        self.seen != programs || !self.unannounced.is_empty()
    }

    /// When the icons are stale only because programs' locks were busy
    /// when they were last gathered (`Bridge::busy`): those programs. The
    /// desktop gathers again once one of them gives its lock up, rather
    /// than every step while it keeps it.
    pub fn waiting_on(&self, programs: &[(u64, u64)]) -> Option<Vec<u64>> {
        if self.seen.len() != programs.len() {
            return None;
        }
        let mut busy = Vec::new();
        for (seen, now) in self.seen.iter().zip(programs) {
            if seen.0 != now.0 {
                return None;
            }
            if seen.1 == UNSEEN {
                busy.push(seen.0);
            } else if seen.1 != now.1 {
                return None;
            }
        }
        (!busy.is_empty()).then_some(busy)
    }

    /// Gathering starts (for these programs, as in [`Bridge::stale`]).
    pub fn begin(&mut self, programs: Vec<(u64, u64)>) {
        self.unannounced.retain(|p| programs.iter().any(|&(q, _)| q == *p));
        self.owed.retain(|d| programs.iter().any(|&(q, _)| q == d.owner.program));
        self.toast_out.retain(|d| programs.iter().any(|&(q, _)| q == d.program));
        self.seen = programs;
        self.gathering = Some(Gathered::default());
        self.since = notifyicon::sequence();
        self.busy_pids.clear();
    }

    /// Program `program`'s lock was busy while gathering (#563): its icons
    /// stay as the taskbar shows them, it is gathered again at the next
    /// step, and it hears `TaskbarCreated` then if it was due to now
    /// (`announce`).
    pub fn busy(&mut self, program: u64, pid: u32, announce: bool) {
        let Some(g) = &mut self.gathering else { return };
        self.busy_pids.push(pid);
        for (at, owner) in self.owners.iter().enumerate().filter(|(_, o)| o.program == program) {
            g.items.push(self.items.get(at).cloned().unwrap_or_default());
            g.owners.push(*owner);
            g.guids.push(self.guids.get(at).copied().flatten());
        }
        for seen in self.seen.iter_mut().filter(|(p, _)| *p == program) {
            seen.1 = UNSEEN;
        }
        if announce && !self.unannounced.contains(&program) {
            self.unannounced.push(program);
        }
    }

    /// Whether program `program` is to hear `TaskbarCreated` now, as the
    /// others did (`announce`) or as it was due to while its lock was
    /// busy; it is not due to any more.
    pub fn announce(&mut self, program: u64, announce: bool) -> bool {
        let owed = self.unannounced.contains(&program);
        self.unannounced.retain(|p| *p != program);
        announce || owed
    }

    /// Input for an icon whose program's lock is busy (#563): it waits,
    /// in order, behind what already waits for it (a move after a move
    /// for the same icon replaces it; when full, the oldest move goes,
    /// else the input). The keyboard went to the program already.
    pub fn owe(&mut self, mut d: Delivery) {
        d.keyboard = false;
        let is_move = |d: &Delivery| d.input == TrayInput::Mouse(0x200);
        if is_move(&d) {
            if let Some(last) = self.owed.iter().rposition(|o| o.owner.program == d.owner.program) {
                if is_move(&self.owed[last]) && self.owed[last].owner == d.owner {
                    self.owed.remove(last);
                }
            }
        }
        if self.owed.len() >= OWED {
            match self.owed.iter().position(is_move) {
                Some(at) => {
                    self.owed.remove(at);
                }
                None => return,
            }
        }
        self.owed.push(d);
    }

    /// Whether input waits for program `program`'s icons (new input must
    /// wait behind it).
    pub fn owes(&self, program: u64) -> bool {
        self.owed.iter().any(|d| d.owner.program == program)
    }

    /// The input waiting for busy programs, oldest first (to try again:
    /// what still cannot be given goes back with [`Bridge::owe`]).
    pub fn take_owed(&mut self) -> Vec<Delivery> {
        core::mem::take(&mut self.owed)
    }

    /// A program's icons, and what it asked of the notification area;
    /// `name`: its file name (its notices' sender); `exe`: its executable,
    /// which the user's choice to show its icons on the taskbar or behind
    /// ^ is kept by (#500).
    pub fn add(&mut self, program: u64, name: &str, gui: &mut GuiState, pid: u32, exe: &str) {
        self.add_with_planes(program, name, gui, pid, exe, &[]);
    }

    /// [`Bridge::add`] of a program's whole state: its icons come with the
    /// planes OTW keeps of their handles (#2141), which draw them as
    /// DrawIconEx does (a mask-1 pixel what is under XOR its colour, a
    /// 32-bit icon's alpha blended).
    pub fn add_state(&mut self, program: u64, name: &str, shared: &mut SharedState, pid: u32, exe: &str) {
        let planes: Vec<(u32, Arc<IconPlanes>)> = shared.gui.tray.iter().filter_map(|t| Some((t.icon, icon_planes::planes_in(shared, t.icon, true)?))).collect();
        self.add_with_planes(program, name, &mut shared.gui, pid, exe, &planes);
    }

    fn add_with_planes(&mut self, program: u64, name: &str, gui: &mut GuiState, pid: u32, exe: &str, planes: &[(u32, Arc<IconPlanes>)]) {
        let Some(g) = &mut self.gathering else { return };
        let planes_of = |handle: u32| planes.iter().find(|(h, _)| *h == handle).map(|(_, p)| p.clone());
        for icon in gui.tray.iter().filter(|t| !t.hidden) {
            g.items.push(TrayItem {
                icon: gui.small_icon(icon.icon).cloned(),
                planes: planes_of(icon.icon),
                tip: icon.tip.clone(),
                own_tip: !icon.shell_tip(),
                exe: exe.to_owned(),
                id: icon.id,
                guid: icon.guid,
            });
            g.owners.push(Owner { program, pid, hwnd: icon.hwnd, id: icon.id });
            g.guids.push(icon.guid);
        }
        let requests = gui.take_tray_requests();
        for balloon in requests.balloons {
            let image = gui
                .tray
                .iter()
                .find(|t| (t.hwnd, t.id) == (balloon.hwnd, balloon.id))
                .and_then(|t| Some(Shown { image: gui.small_icon(t.icon)?.clone(), planes: planes_of(t.icon) }));
            g.balloons.push((Owner { program, pid, hwnd: balloon.hwnd, id: balloon.id }, name.to_owned(), balloon, image));
        }
        if let Some((hwnd, id)) = requests.focus {
            g.focus = Some(Owner { program, pid, hwnd, id });
        }
        for request in gui.take_toast_requests() {
            g.toasts.push((program, pid, name.to_owned(), request));
        }
    }

    /// Gathered: the taskbar shows the icons, notices come and go, the
    /// keyboard goes where a program asked; where the icons are is
    /// published for `Shell_NotifyIconGetRect`.
    pub fn finish(&mut self, shell: &mut Shell) {
        let Some(mut g) = self.gathering.take() else { return };
        // In a steady order (#500): the programs come in the desktop's
        // order, which changes as their windows come to the front.
        let order = steady_order(&self.owners, &g.owners);
        g.items = order.iter().map(|&i| g.items[i].clone()).collect();
        g.owners = order.iter().map(|&i| g.owners[i]).collect();
        g.guids = order.iter().map(|&i| g.guids[i]).collect();
        self.items = g.items.clone();
        shell.set_tray(g.items);
        self.owners = g.owners;
        self.guids = g.guids;
        // A notice whose icon went leaves the screen; what it said stays in
        // the list, no longer answered.
        let gone: Vec<u64> = self.notices.iter().filter(|(_, o)| !self.owners.contains(o)).map(|(t, _)| *t).collect();
        for token in gone {
            shell.orphan_notice(token);
        }
        for (owner, name, balloon, image) in g.balloons {
            // Its icon's latest balloon.
            let latest = self.notices.iter().rev().find(|(_, o)| *o == owner).map(|(t, _)| *t);
            if balloon.text.is_empty() {
                // Taken back.
                if let Some(token) = latest {
                    shell.hide_notice(token);
                }
                continue;
            }
            self.next_token += 1;
            self.notices.push((self.next_token, owner));
            shell.show_notice(balloon_notice(&name, self.next_token, &balloon.title, &balloon.text, balloon.flags, image), latest);
            // An icon behind ^ calling: ^ lights up once (#500).
            if let Some(index) = self.owners.iter().position(|o| *o == owner) {
                shell.program_icon_attention(index);
            }
        }
        for (program, pid, name, request) in g.toasts {
            self.toast_request(shell, program, pid, &name, request);
        }
        if let Some(index) = g.focus.and_then(|f| self.owners.iter().position(|o| *o == f)) {
            shell.focus_program_icon(index);
        }
        shell.take_program_icons_moved();
        self.publish(shell);
        // (Published again only when the screen changes: every icon not
        // gathered yet keeps its place then.)
        self.since = 0;
    }

    /// A program's toast shown or taken back (#584).
    fn toast_request(&mut self, shell: &mut Shell, program: u64, pid: u32, name: &str, request: Request) {
        match request {
            Request::Show(toast) => {
                // A toast of the same tag and group (and sender) replaces
                // it.
                let replaces = self
                    .toasts
                    .iter()
                    .find(|t| !toast.tag.is_empty() && t.app_id == toast.app_id && t.tag == toast.tag && t.group == toast.group)
                    .map(|t| t.token);
                self.toasts.retain(|t| Some(t.token) != replaces);
                self.next_token += 1;
                let token = self.next_token;
                let choices = toast
                    .actions
                    .iter()
                    .map(|a| matches!(a.activation, toasts::Activation::Foreground | toasts::Activation::Background).then(|| a.arguments.clone()))
                    .collect();
                self.toasts.push(ShownToast {
                    token,
                    program,
                    pid,
                    key: toast.key,
                    app_id: toast.app_id.clone(),
                    tag: toast.tag.clone(),
                    group: toast.group.clone(),
                    launch: toast.launch.clone(),
                    choices,
                });
                // Its pictures (#1015): the app logo as its icon, the hero
                // or inline picture under its text.
                let (logo, picture) = shell.toast_pictures(&toast);
                let mut notice = toast_notice(name, token, &toast);
                if logo.is_some() {
                    notice = notice.icon(logo);
                }
                if let Some(picture) = picture {
                    notice = notice.picture(picture);
                }
                shell.show_toast(notice, replaces, toast.suppress_popup);
                // Its ExpirationTime, ahead (#1016).
                if toast.expires_us != 0 {
                    shell.expire_notice_at(token, toast.expires_us);
                }
            }
            Request::Hide(key) => {
                let gone: Vec<u64> = self.toasts.iter().filter(|t| t.program == program && t.key == key).map(|t| t.token).collect();
                self.toasts.retain(|t| !gone.contains(&t.token));
                for token in gone {
                    shell.hide_notice(token);
                }
            }
            Request::Remove { app_id, tag, group } => {
                let matches = |t: &ShownToast| t.app_id == app_id && tag.as_ref().is_none_or(|g| *g == t.tag) && group.as_ref().is_none_or(|g| *g == t.group);
                let gone: Vec<u64> = self.toasts.iter().filter(|t| matches(t)).map(|t| t.token).collect();
                self.toasts.retain(|t| !gone.contains(&t.token));
                for token in gone {
                    shell.hide_notice(token);
                }
            }
        }
    }

    /// What became of the programs' toasts since the last call (and what
    /// a busy program could not be given before).
    pub fn take_toast_events(&mut self) -> Vec<ToastDelivery> {
        core::mem::take(&mut self.toast_out)
    }

    /// A toast's event whose program's lock was busy: it waits.
    pub fn owe_toast(&mut self, d: ToastDelivery) {
        if self.toast_out.len() < OWED {
            self.toast_out.push(d);
        }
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
            .enumerate()
            .map(|(index, ((o, guid), rect))| Placed { pid: o.pid, hwnd: o.hwnd, id: o.id, guid: *guid, rect, on_bar: shell.on_bar(index) })
            .collect();
        notifyicon::publish(placed, Some(shell.program_icon_slots()), self.since, &self.busy_pids);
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
        // The icons moved (the grid of hidden ones opened or closed, the
        // user moved one): where they are, again (#500).
        if shell.take_program_icons_moved() {
            self.publish(shell);
        }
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
            if let Some(at) = self.toasts.iter().position(|t| t.token == token) {
                let (heard, done) = toast_event(&self.toasts[at], event);
                if let Some(event) = heard {
                    self.toast_out.push(ToastDelivery { program: self.toasts[at].program, pid: self.toasts[at].pid, event });
                }
                if done {
                    self.toasts.remove(at);
                }
                continue;
            }
            let Some(owner) = self.notices.iter().find(|(t, _)| *t == token).map(|(_, o)| *o) else { continue };
            if matches!(event, notice::Event::Clicked | notice::Event::Chose(_) | notice::Event::Forgotten) {
                self.notices.retain(|(t, _)| *t != token);
            }
            let Some(input) = notice_input(event) else { continue };
            let at = self.owners.iter().position(|o| *o == owner).and_then(|i| shell.program_icon_rects().get(i).map(|r| (r.left + r.width() / 2, r.top + r.height() / 2))).unwrap_or((0, 0));
            out.push(Delivery { owner, input, at, user: matches!(event, notice::Event::Clicked | notice::Event::Chose(_)), keyboard: false });
        }
        out
    }
}

