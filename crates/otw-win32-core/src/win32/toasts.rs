//! WinRT toast notifications between a program and the desktop (#584).
//!
//! A program shows a toast with `ToastNotifier::Show` (`winrt`'s toast
//! classes, in the COM family): what its XML says becomes a [`Toast`],
//! which waits in its `GuiState` ([`GuiState::toast_request`]) until the
//! desktop gathers it with the notification-area icons and shows it as a
//! notice. What the user does with the notice comes back as an [`Event`]
//! ([`GuiState::toast_event`]), which the program hears on a thread of
//! its own, as Windows calls a toast's handlers on one of its pool's
//! threads.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::GuiState;

/// How a toast's button activates its program (`activationType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Activation {
    /// The program hears `Activated` with the button's arguments.
    #[default]
    Foreground,
    /// The same, for the program running (a background task, which
    /// unpackaged programs do not have, is not started).
    Background,
    /// The arguments are a link (a URI) to open.
    Protocol,
    /// The system's own: `dismiss` (and `snooze`, which OTW treats as
    /// dismiss: there is no snoozing).
    System,
}

/// A button (`<action>`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Action {
    pub label: String,
    pub arguments: String,
    pub activation: Activation,
}

/// Buttons a toast may have (`<actions>` takes five).
pub const ACTIONS: usize = 5;

/// A toast, as its program asked for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Toast {
    /// Which toast of the program it is (its object).
    pub key: u32,
    /// Whose (the AppUserModelID the notifier was made for).
    pub app_id: String,
    /// The first text, and the rest (at most two more lines).
    pub title: String,
    pub lines: Vec<String>,
    /// The text placed as `attribution` ("Via SMS").
    pub attribution: String,
    /// The pictures' sources: the app logo's (`appLogoOverride`, or a
    /// legacy template's image), the hero's and an inline one.
    pub logo: String,
    pub hero: String,
    pub inline: String,
    /// The app logo cropped to a circle (`hint-crop="circle"`).
    pub logo_circle: bool,
    /// The toast's own arguments (`launch`), heard when it is clicked.
    pub launch: String,
    pub actions: Vec<Action>,
    /// An alarm, a reminder or a call: do not disturb lets it through
    /// and it stays until answered.
    pub urgent: bool,
    pub sticky: bool,
    /// `duration="long"`: 25 seconds.
    pub long: bool,
    /// `<audio silent="true">`.
    pub silent: bool,
    /// `Tag` and `Group`: a toast of the same pair replaces it.
    pub tag: String,
    pub group: String,
    /// `SuppressPopup`: into the notification centre without a card.
    pub suppress_popup: bool,
    /// Its `ExpirationTime`, ahead (Unix microseconds; 0: none): it goes
    /// from the screen and the list then, its program told nothing
    /// (measured, #1016).
    pub expires_us: i64,
}

/// How long a `duration="long"` toast stays (Windows: 25 seconds).
pub const LONG_SECONDS: u64 = 25;

/// What a program asks of the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Show(Toast),
    /// `Hide`: off the screen and out of the list.
    Hide(u32),
    /// The history's `Remove...`/`Clear...` of an AppUserModelID: its
    /// toasts of `tag` and `group` (None: any).
    Remove { app_id: String, tag: Option<String>, group: Option<String> },
}

/// `ToastDismissalReason`.
pub const USER_CANCELED: u32 = 0;
pub const APPLICATION_HIDDEN: u32 = 1;
pub const TIMED_OUT: u32 = 2;

/// What became of a toast, for its program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Clicked: the toast's `launch`, or the button's arguments.
    Activated(u32, String),
    /// Gone from the screen ([`USER_CANCELED`], [`APPLICATION_HIDDEN`],
    /// [`TIMED_OUT`]).
    Dismissed(u32, u32),
    /// It could not be shown (an HRESULT).
    Failed(u32, u32),
}

impl Event {
    /// The toast it is about.
    pub fn key(&self) -> u32 {
        match self {
            Event::Activated(key, _) | Event::Dismissed(key, _) | Event::Failed(key, _) => *key,
        }
    }
}

impl GuiState {
    /// A program's toast request, for the desktop: it gathers them with
    /// the notification-area icons, when those change.
    pub fn toast_request(&mut self, request: Request) {
        self.toast_requests.push(request);
        self.mark_tray_changed();
    }

    /// The toast requests since the last call.
    pub fn take_toast_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.toast_requests)
    }

    /// What became of one of the program's toasts.
    pub fn toast_event(&mut self, event: Event) {
        self.toast_events.push(event);
    }

    /// Whether events wait for the program (cheap: asked at every call).
    pub fn has_toast_events(&self) -> bool {
        !self.toast_events.is_empty()
    }

    pub fn take_toast_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.toast_events)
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
    fn a_request_waits_for_the_desktop_and_marks_the_icons_changed() {
        let mut gui = GuiState::default();
        let before = gui.tray_generation();
        gui.toast_request(Request::Hide(7));
        assert_ne!(gui.tray_generation(), before, "the desktop gathers when the icons' generation moves");
        assert_eq!(gui.take_toast_requests(), [Request::Hide(7)]);
        assert!(gui.take_toast_requests().is_empty());
        assert!(!gui.has_toast_events());
        gui.toast_event(Event::Dismissed(7, TIMED_OUT));
        assert!(gui.has_toast_events());
        assert_eq!(gui.take_toast_events().iter().map(Event::key).collect::<Vec<_>>(), [7]);
    }
}
