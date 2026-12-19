//! Where sound plays: the outputs the sound drivers offer (a card's
//! speakers, its headphone jack, its line out, a monitor's HDMI or
//! DisplayPort, later USB and Bluetooth), which of them is the one
//! playing now, and the rules for changing it (#501).
//!
//! - The user chooses one (`choose`): it plays from now on, every
//!   program's streams included, and it is the one wanted after a
//!   restart too (`preferred`).
//! - Plugging headphones in switches to them, if the user allows it
//!   (`auto_switch`, on unless turned off).
//! - Unplugging the output playing goes back to the one played before
//!   (the most recent still there), and stops no stream.
//! - Each output keeps a volume and mute of its own (`level`): the
//!   mixer's master volume is the current output's.
//!
//! What changed is kept as a short list of numbered events (`events_since`)
//! that each process reads at its own pace, to tell its programs
//! (`IMMNotificationClient`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, VecDeque};

/// What an output is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Speakers,
    Headphones,
    LineOut,
    Hdmi,
    DisplayPort,
    Usb,
    Bluetooth,
}

impl Kind {
    /// Its name in words ("Headphones").
    pub fn word(self) -> &'static str {
        match self {
            Kind::Speakers => "Speakers",
            Kind::Headphones => "Headphones",
            Kind::LineOut => "Line out",
            Kind::Hdmi => "HDMI",
            Kind::DisplayPort => "DisplayPort",
            Kind::Usb => "USB audio",
            Kind::Bluetooth => "Bluetooth",
        }
    }

    /// The endpoint's form factor as WASAPI tells programs
    /// (`PKEY_AudioEndpoint_FormFactor`, `EndpointFormFactor`): Speakers
    /// 1, LineLevel 2, Headphones 3, DigitalAudioDisplayDevice 9.
    pub fn form_factor(self) -> u32 {
        match self {
            Kind::Speakers | Kind::Usb => 1,
            Kind::LineOut => 2,
            Kind::Headphones | Kind::Bluetooth => 3,
            Kind::Hdmi | Kind::DisplayPort => 9,
        }
    }

    /// Whether plugging it in takes the sound (if the user allows it):
    /// headphones, as on Windows' laptops.
    fn takes_over(self) -> bool {
        matches!(self, Kind::Headphones)
    }
}

/// An output a driver offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// Its stable name, the same after a restart ("hda:0:14": the card's
    /// codec 0, pin 0x14).
    pub id: String,
    /// What it is called ("Speakers", "Headphones").
    pub name: String,
    /// The device it is on ("HD Audio").
    pub device: String,
    pub kind: Kind,
    /// Plugged in (an output without a jack sense always is).
    pub present: bool,
}

impl Output {
    pub fn new(id: &str, name: &str, device: &str, kind: Kind, present: bool) -> Self {
        Self { id: id.to_owned(), name: name.to_owned(), device: device.to_owned(), kind, present }
    }

    /// Its full name, as Windows names an endpoint: "Speakers (HD Audio)".
    pub fn label(&self) -> String {
        format!("{} ({})", self.name, self.device)
    }
}

/// What changed, for the programs that listen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A driver offered an output not known before.
    Added(String),
    /// An output was plugged in (true) or unplugged.
    State(String, bool),
    /// Another output (or none) plays now.
    Default(Option<String>),
}

/// The most events kept for processes to catch up with.
const KEPT: usize = 64;

/// Events made so far, by any `Outputs`: a cheap look, without the
/// mixer's lock, at whether there is anything new (a process's waits ask
/// it often).
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many events there have been (it only grows).
pub fn changes() -> u64 {
    CHANGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The level an output starts at before anyone set it.
pub const FIRST_LEVEL: (f32, bool) = (1.0, false);

#[derive(Clone, Debug)]
pub struct Outputs {
    list: Vec<Output>,
    current: Option<String>,
    /// The outputs played, the most recent last (where unplugging goes
    /// back to).
    history: Vec<String>,
    /// The one the user chose last: it plays whenever it is there.
    preferred: Option<String>,
    /// Each output's volume and mute, also of those not there now.
    levels: BTreeMap<String, (f32, bool)>,
    /// Plugging headphones in switches to them.
    pub auto_switch: bool,
    events: VecDeque<(u64, Event)>,
    next_event: u64,
}

impl Default for Outputs {
    fn default() -> Self {
        Self::new()
    }
}

impl Outputs {
    pub const fn new() -> Self {
        Self {
            list: Vec::new(),
            current: None,
            history: Vec::new(),
            preferred: None,
            levels: BTreeMap::new(),
            auto_switch: true,
            events: VecDeque::new(),
            next_event: 1,
        }
    }

    /// Every output known, present or not, in the order they were offered.
    pub fn list(&self) -> &[Output] {
        &self.list
    }

    /// Those plugged in: what the user can choose from.
    pub fn present(&self) -> Vec<&Output> {
        self.list.iter().filter(|o| o.present).collect()
    }

    pub fn get(&self, id: &str) -> Option<&Output> {
        self.list.iter().find(|o| o.id == id)
    }

    /// The output playing now.
    pub fn current(&self) -> Option<&Output> {
        self.current.as_deref().and_then(|id| self.get(id))
    }

    pub fn current_id(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn preferred(&self) -> Option<&str> {
        self.preferred.as_deref()
    }

    /// The user's choice, as kept from before a restart: it plays as soon
    /// as it is there.
    pub fn set_preferred(&mut self, id: Option<&str>) {
        self.preferred = id.map(str::to_owned);
        if let Some(id) = id {
            if self.get(id).is_some_and(|o| o.present) {
                self.switch(Some(id.to_owned()));
            }
        }
    }

    /// An output's volume and mute.
    pub fn level(&self, id: &str) -> (f32, bool) {
        self.levels.get(id).copied().unwrap_or(FIRST_LEVEL)
    }

    /// Every level set, by output (to keep them).
    pub fn levels(&self) -> &BTreeMap<String, (f32, bool)> {
        &self.levels
    }

    pub fn set_level(&mut self, id: &str, volume: f32, muted: bool) {
        self.levels.insert(id.to_owned(), (volume.clamp(0.0, 1.0), muted));
    }

    /// A driver offers an output (again, after a restart of the driver:
    /// then only its name and state change). Returns whether the output
    /// playing changed.
    pub fn add(&mut self, output: Output) -> bool {
        let before = self.current.clone();
        match self.list.iter().position(|o| o.id == output.id) {
            Some(index) => {
                let present = output.present;
                let id = output.id.clone();
                let was = self.list[index].present;
                self.list[index] = Output { present: was, ..output };
                if was != present {
                    self.set_present(&id, present);
                }
            }
            None => {
                let id = output.id.clone();
                let present = output.present;
                self.list.push(output);
                self.push(Event::Added(id.clone()));
                if present && self.preferred.as_deref() == Some(id.as_str()) {
                    self.switch(Some(id));
                }
            }
        }
        self.settle();
        self.current != before
    }

    /// The user chose `id`: it plays from now on. Whether it could (it is
    /// there).
    pub fn choose(&mut self, id: &str) -> bool {
        if !self.get(id).is_some_and(|o| o.present) {
            return false;
        }
        self.preferred = Some(id.to_owned());
        self.switch(Some(id.to_owned()));
        true
    }

    /// A jack sensed a plug going in (true) or out. Returns whether the
    /// output playing changed.
    pub fn set_present(&mut self, id: &str, present: bool) -> bool {
        let before = self.current.clone();
        let Some(output) = self.list.iter_mut().find(|o| o.id == id) else { return false };
        if output.present == present {
            return false;
        }
        output.present = present;
        let kind = output.kind;
        self.push(Event::State(id.to_owned(), present));
        if present {
            let wanted = self.preferred.as_deref() == Some(id) && self.current.as_deref() != self.preferred.as_deref();
            if (self.auto_switch && kind.takes_over()) || wanted {
                self.switch(Some(id.to_owned()));
            }
        } else if self.current.as_deref() == Some(id) {
            // Back to the one before that is still there (or else the
            // first there is), straight away.
            let back = self.history.iter().rev().find(|h| h.as_str() != id && self.get(h).is_some_and(|o| o.present)).cloned();
            let back = back.or_else(|| self.list.iter().find(|o| o.present).map(|o| o.id.clone()));
            self.switch(back);
        }
        self.settle();
        self.current != before
    }

    /// Something plays whenever an output is there: the first one offered,
    /// if nothing chose one.
    fn settle(&mut self) {
        if self.current().is_some_and(|o| o.present) {
            return;
        }
        let first = self.list.iter().find(|o| o.present).map(|o| o.id.clone());
        if first != self.current {
            self.switch(first);
        }
    }

    fn switch(&mut self, to: Option<String>) {
        if to == self.current {
            return;
        }
        if let Some(id) = &to {
            self.history.retain(|h| h != id);
            self.history.push(id.clone());
            if self.history.len() > 16 {
                self.history.remove(0);
            }
        }
        self.current = to.clone();
        self.push(Event::Default(to));
    }

    fn push(&mut self, event: Event) {
        CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.events.push_back((self.next_event, event));
        self.next_event += 1;
        if self.events.len() > KEPT {
            self.events.pop_front();
        }
    }

    /// The number the next event will have: a process starting to listen
    /// begins here.
    pub fn next_event(&self) -> u64 {
        self.next_event
    }

    /// The events numbered `from` on (those still kept), and where to go
    /// on from.
    pub fn events_since(&self, from: u64) -> (Vec<Event>, u64) {
        let events = self.events.iter().filter(|(n, _)| *n >= from).map(|(_, e)| e.clone()).collect();
        (events, self.next_event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Outputs {
        let mut outputs = Outputs::new();
        outputs.add(Output::new("hda:0:14", "Speakers", "HD Audio", Kind::Speakers, true));
        outputs.add(Output::new("hda:0:21", "Headphones", "HD Audio", Kind::Headphones, false));
        outputs.add(Output::new("hda:0:1b", "Line out", "HD Audio", Kind::LineOut, true));
        outputs
    }

    fn current(outputs: &Outputs) -> Option<&str> {
        outputs.current_id()
    }

    #[test]
    fn the_first_output_offered_plays_and_the_list_has_only_those_plugged_in() {
        let outputs = card();
        assert_eq!(current(&outputs), Some("hda:0:14"));
        assert_eq!(outputs.present().iter().map(|o| o.label()).collect::<Vec<_>>(), ["Speakers (HD Audio)", "Line out (HD Audio)"]);
        assert_eq!(outputs.list().len(), 3);
        assert!(Outputs::new().current().is_none(), "no card: nothing plays");
    }

    #[test]
    fn choosing_an_output_plays_there_and_is_remembered() {
        let mut outputs = card();
        assert!(outputs.choose("hda:0:1b"));
        assert_eq!((current(&outputs), outputs.preferred()), (Some("hda:0:1b"), Some("hda:0:1b")));
        assert!(!outputs.choose("hda:0:21"), "not plugged in");
        assert!(!outputs.choose("nothing"));
        assert_eq!(current(&outputs), Some("hda:0:1b"));
    }

    #[test]
    fn headphones_plugged_in_take_the_sound_unless_the_user_said_no() {
        let mut outputs = card();
        assert!(outputs.set_present("hda:0:21", true));
        assert_eq!(current(&outputs), Some("hda:0:21"));
        // Out again: back to the speakers, which played before.
        assert!(outputs.set_present("hda:0:21", false));
        assert_eq!(current(&outputs), Some("hda:0:14"));
        outputs.auto_switch = false;
        assert!(!outputs.set_present("hda:0:21", true));
        assert_eq!(current(&outputs), Some("hda:0:14"));
        assert!(!outputs.set_present("hda:0:21", true), "no change: nothing to do");
    }

    #[test]
    fn unplugging_the_output_playing_goes_back_to_the_last_one_still_there() {
        let mut outputs = card();
        outputs.choose("hda:0:1b");
        outputs.set_present("hda:0:21", true);
        assert_eq!(current(&outputs), Some("hda:0:21"));
        // The line out played last before the headphones.
        outputs.set_present("hda:0:21", false);
        assert_eq!(current(&outputs), Some("hda:0:1b"));
        // That one goes too: the speakers, played before it.
        outputs.set_present("hda:0:1b", false);
        assert_eq!(current(&outputs), Some("hda:0:14"));
        // Nothing left: nothing plays, and the first back plays.
        outputs.set_present("hda:0:14", false);
        assert_eq!(current(&outputs), None);
        outputs.set_present("hda:0:1b", true);
        assert_eq!(current(&outputs), Some("hda:0:1b"), "the user's choice, and the only one there");
    }

    #[test]
    fn unplugging_another_output_changes_nothing() {
        let mut outputs = card();
        assert!(!outputs.set_present("hda:0:1b", false));
        assert_eq!(current(&outputs), Some("hda:0:14"));
    }

    #[test]
    fn the_users_choice_plays_again_when_it_comes_back_or_after_a_restart() {
        let mut outputs = card();
        outputs.choose("hda:0:1b");
        outputs.set_present("hda:0:1b", false);
        assert_eq!(current(&outputs), Some("hda:0:14"));
        outputs.set_present("hda:0:1b", true);
        assert_eq!(current(&outputs), Some("hda:0:1b"), "the one the user chose, back");
        // After a restart the choice is set before or after the driver
        // offers the output: it plays either way.
        let mut early = Outputs::new();
        early.set_preferred(Some("hda:0:1b"));
        early.add(Output::new("hda:0:14", "Speakers", "HD Audio", Kind::Speakers, true));
        assert_eq!(current(&early), Some("hda:0:14"));
        early.add(Output::new("hda:0:1b", "Line out", "HD Audio", Kind::LineOut, true));
        assert_eq!(current(&early), Some("hda:0:1b"));
        let mut late = card();
        late.set_preferred(Some("hda:0:1b"));
        assert_eq!(current(&late), Some("hda:0:1b"));
        late.set_preferred(Some("hda:0:21"));
        assert_eq!(current(&late), Some("hda:0:1b"), "not there: it waits");
    }

    #[test]
    fn each_output_keeps_its_own_level() {
        let mut outputs = card();
        assert_eq!(outputs.level("hda:0:21"), FIRST_LEVEL);
        outputs.set_level("hda:0:14", 0.8, false);
        outputs.set_level("hda:0:21", 0.2, true);
        outputs.set_level("hda:0:1b", 1.7, false);
        assert_eq!(outputs.level("hda:0:14"), (0.8, false));
        assert_eq!(outputs.level("hda:0:21"), (0.2, true));
        assert_eq!(outputs.level("hda:0:1b"), (1.0, false), "no louder than full");
        assert_eq!(outputs.levels().len(), 3);
    }

    #[test]
    fn a_driver_offering_an_output_again_keeps_its_state() {
        let mut outputs = card();
        outputs.set_present("hda:0:21", true);
        let (_, from) = outputs.events_since(0);
        assert!(!outputs.add(Output::new("hda:0:21", "Headphones", "HD Audio", Kind::Headphones, true)));
        assert_eq!(outputs.events_since(from).0, [], "nothing new");
        assert_eq!(outputs.list().len(), 3);
        assert!(outputs.add(Output::new("hda:0:21", "Headphones", "HD Audio", Kind::Headphones, false)));
        assert_eq!(current(&outputs), Some("hda:0:14"));
    }

    #[test]
    fn listeners_read_what_changed_in_order_from_where_they_were() {
        let mut outputs = Outputs::new();
        let start = outputs.next_event();
        outputs.add(Output::new("a", "Speakers", "HD Audio", Kind::Speakers, true));
        outputs.add(Output::new("b", "Headphones", "HD Audio", Kind::Headphones, false));
        let (events, next) = outputs.events_since(start);
        assert_eq!(events, [Event::Added("a".into()), Event::Default(Some("a".into())), Event::Added("b".into())]);
        outputs.set_present("b", true);
        let (events, after) = outputs.events_since(next);
        assert_eq!(events, [Event::State("b".into(), true), Event::Default(Some("b".into()))]);
        outputs.set_present("a", false);
        outputs.set_present("b", false);
        assert_eq!(outputs.events_since(after).0, [Event::State("a".into(), false), Event::State("b".into(), false), Event::Default(None)]);
        // Only the last few are kept.
        for _ in 0..100 {
            outputs.set_present("a", true);
            outputs.set_present("a", false);
        }
        assert_eq!(outputs.events_since(0).0.len(), KEPT);
    }

    #[test]
    fn kinds_in_words_and_as_form_factors() {
        assert_eq!(Kind::Headphones.word(), "Headphones");
        assert_eq!(Kind::DisplayPort.word(), "DisplayPort");
        assert_eq!([Kind::Speakers, Kind::LineOut, Kind::Headphones, Kind::Hdmi].map(Kind::form_factor), [1, 2, 3, 9]);
    }
}
