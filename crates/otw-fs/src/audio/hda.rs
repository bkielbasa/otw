//! Intel High Definition Audio: what the kernel's driver says to the
//! controller and its codecs, apart from the hardware itself — the codec
//! commands ("verbs") and their encoding, the controller's registers and
//! buffer descriptors, finding a codec's widgets and a path from a
//! converter (DAC) to an output pin, and the commands that set that path up
//! to play a stream; and the other way, a path from an input pin (line in,
//! microphone) to a converter (ADC) and the commands that make it record.
//!
//! The specification is Intel's "High Definition Audio Specification"
//! revision 1.0a. A codec is a tree of nodes: the root (node 0), its
//! function groups (an audio one, AFG), and the AFG's widgets: converters
//! (DACs, ADCs), mixers, selectors and pin complexes (the jacks and
//! speakers). Each widget lists the widgets it takes input from.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

// ── The controller's registers (offsets in its memory BAR) ──────────────

pub const GCAP: u32 = 0x00;
pub const GCTL: u32 = 0x08;
pub const STATESTS: u32 = 0x0E;
pub const INTCTL: u32 = 0x20;
pub const CORBLBASE: u32 = 0x40;
pub const CORBUBASE: u32 = 0x44;
pub const CORBWP: u32 = 0x48;
pub const CORBRP: u32 = 0x4A;
pub const CORBCTL: u32 = 0x4C;
pub const CORBSIZE: u32 = 0x4E;
pub const RIRBLBASE: u32 = 0x50;
pub const RIRBUBASE: u32 = 0x54;
pub const RIRBWP: u32 = 0x58;
pub const RINTCNT: u32 = 0x5A;
pub const RIRBCTL: u32 = 0x5C;
pub const RIRBSTS: u32 = 0x5D;
pub const RIRBSIZE: u32 = 0x5E;
pub const DPLBASE: u32 = 0x70;
pub const DPUBASE: u32 = 0x74;

/// A stream descriptor's registers, from its start.
pub mod sd {
    /// Control (3 bytes): reset, run, interrupt on completion; the stream
    /// number in bits 20..24.
    pub const CTL: u32 = 0x00;
    pub const STS: u32 = 0x03;
    /// Link position in buffer: bytes of the cyclic buffer played.
    pub const LPIB: u32 = 0x04;
    /// Cyclic buffer length (bytes).
    pub const CBL: u32 = 0x08;
    /// Last valid index of the buffer descriptor list.
    pub const LVI: u32 = 0x0C;
    pub const FMT: u32 = 0x12;
    pub const BDPL: u32 = 0x18;
    pub const BDPU: u32 = 0x1C;

    pub const CTL_RESET: u32 = 1 << 0;
    pub const CTL_RUN: u32 = 1 << 1;
}

/// Where input stream descriptor `index` starts: the first ones.
pub fn input_stream(index: u32) -> u32 {
    0x80 + index * 0x20
}

/// How many input streams the controller has (GCAP bits 8..12).
pub fn input_streams(gcap: u16) -> u32 {
    (gcap >> 8 & 0xF) as u32
}

/// Where output stream descriptor `index` starts: after the input
/// streams' (GCAP bits 8..12 counts them).
pub fn output_stream(gcap: u16, index: u32) -> u32 {
    let inputs = (gcap >> 8 & 0xF) as u32;
    0x80 + (inputs + index) * 0x20
}

/// How many output streams the controller has (GCAP bits 12..16).
pub fn output_streams(gcap: u16) -> u32 {
    (gcap >> 12 & 0xF) as u32
}

/// The largest command or response ring a controller offers, from the
/// capability half of CORBSIZE or RIRBSIZE: the code to write back and the
/// ring's entries.
pub fn ring_size(size_register: u8) -> (u8, usize) {
    if size_register & 0x40 != 0 {
        (2, 256)
    } else if size_register & 0x20 != 0 {
        (1, 16)
    } else {
        (0, 2)
    }
}

/// A buffer descriptor list entry: where a piece of the cyclic buffer is,
/// its length, and whether to interrupt when it has been played.
pub fn bdl_entry(address: u64, length: u32, interrupt: bool) -> [u8; 16] {
    let mut entry = [0u8; 16];
    entry[..8].copy_from_slice(&address.to_le_bytes());
    entry[8..12].copy_from_slice(&length.to_le_bytes());
    entry[12..16].copy_from_slice(&u32::from(interrupt).to_le_bytes());
    entry
}

/// A response in the RIRB (8 bytes): the response, and whether it came
/// unasked (an unsolicited response) and from which codec.
pub fn rirb_entry(bytes: &[u8]) -> (u32, bool, u8) {
    let response = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let extended = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    (response, extended & 0x10 != 0, (extended & 0xF) as u8)
}

// ── Codec commands ───────────────────────────────────────────────────────

/// Verbs with a 12-bit identifier and an 8-bit payload.
pub mod verb {
    pub const GET_PARAMETER: u16 = 0xF00;
    pub const GET_CONNECTION_SELECT: u16 = 0xF01;
    pub const SET_CONNECTION_SELECT: u16 = 0x701;
    pub const GET_CONNECTION_LIST: u16 = 0xF02;
    pub const SET_POWER_STATE: u16 = 0x705;
    pub const SET_CHANNEL_STREAM: u16 = 0x706;
    pub const SET_PIN_CONTROL: u16 = 0x707;
    pub const SET_EAPD: u16 = 0x70C;
    /// A pin's presence detect (#501): bit 31 of the answer is set while
    /// something is plugged in (and bit 30 while a monitor's ELD is valid).
    pub const GET_PIN_SENSE: u16 = 0xF09;
    /// Start a measurement, on pins that need one before GET_PIN_SENSE.
    pub const EXECUTE_PIN_SENSE: u16 = 0x709;
    pub const GET_CONFIG_DEFAULT: u16 = 0xF1C;
    pub const FUNCTION_RESET: u16 = 0x7FF;
    /// 4-bit identifiers with a 16-bit payload.
    pub const SET_CONVERTER_FORMAT: u8 = 0x2;
    pub const SET_AMP_GAIN_MUTE: u8 = 0x3;
}

/// What GET_PARAMETER asks for.
pub mod param {
    pub const VENDOR_ID: u8 = 0x00;
    pub const NODE_COUNT: u8 = 0x04;
    pub const FUNCTION_TYPE: u8 = 0x05;
    pub const AUDIO_CAPS: u8 = 0x09;
    pub const PCM: u8 = 0x0A;
    pub const PIN_CAPS: u8 = 0x0C;
    pub const AMP_IN_CAPS: u8 = 0x0D;
    pub const CONNECTION_LIST_LENGTH: u8 = 0x0E;
    pub const AMP_OUT_CAPS: u8 = 0x12;
}

/// A command with a 12-bit verb: codec address, node, verb, payload.
pub fn command(codec: u8, node: u8, verb: u16, payload: u8) -> u32 {
    (codec as u32 & 0xF) << 28 | (node as u32 & 0x7F) << 20 | (verb as u32 & 0xFFF) << 8 | payload as u32
}

/// A command with a 4-bit verb and a 16-bit payload.
pub fn command16(codec: u8, node: u8, verb: u8, payload: u16) -> u32 {
    (codec as u32 & 0xF) << 28 | (node as u32 & 0x7F) << 20 | (verb as u32 & 0xF) << 16 | payload as u32
}

pub fn get_parameter(codec: u8, node: u8, parameter: u8) -> u32 {
    command(codec, node, verb::GET_PARAMETER, parameter)
}

/// SET_AMP_GAIN_MUTE's payload: output or input amplifier (input `index`),
/// both channels, `gain` steps, muted or not.
pub fn amp_payload(output: bool, index: u8, gain: u8, mute: bool) -> u16 {
    let direction = if output { 1 << 15 } else { 1 << 14 };
    direction | 1 << 13 | 1 << 12 | (index as u16 & 0xF) << 8 | u16::from(mute) << 7 | (gain as u16 & 0x7F)
}

/// The stream format word (SDnFMT, SET_CONVERTER_FORMAT) for PCM at
/// `rate` with `bits` bits and `channels` channels: a base rate (48 or
/// 44.1 kHz) times 1–4, divided by 1–8.
pub fn stream_format(rate: u32, bits: u16, channels: u16) -> Option<u16> {
    let bits_code = match bits {
        8 => 0,
        16 => 1,
        20 => 2,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    if !(1..=16).contains(&channels) {
        return None;
    }
    for (base, base_bit) in [(48_000u32, 0u16), (44_100, 1)] {
        for multiply in 1..=4u32 {
            for divide in 1..=8u32 {
                if base * multiply == rate * divide {
                    return Some(
                        base_bit << 14 | ((multiply - 1) as u16) << 11 | ((divide - 1) as u16) << 8 | bits_code << 4 | (channels - 1),
                    );
                }
            }
        }
    }
    None
}

// ── Widgets ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Output,
    Input,
    Mixer,
    Selector,
    Pin,
    Power,
    VolumeKnob,
    Beep,
    Other,
}

impl Kind {
    /// From the audio widget capabilities (bits 20..24).
    pub fn of(caps: u32) -> Self {
        match caps >> 20 & 0xF {
            0 => Kind::Output,
            1 => Kind::Input,
            2 => Kind::Mixer,
            3 => Kind::Selector,
            4 => Kind::Pin,
            5 => Kind::Power,
            6 => Kind::VolumeKnob,
            7 => Kind::Beep,
            _ => Kind::Other,
        }
    }
}

/// What a pin is connected to, by its configuration default (bits 20..24).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Device {
    Speaker,
    Headphones,
    LineOut,
    LineIn,
    Microphone,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Widget {
    pub node: u8,
    pub caps: u32,
    pub pin_caps: u32,
    /// The pin's configuration default.
    pub config: u32,
    /// Output and input amplifier capabilities (the function group's when
    /// the widget has none of its own).
    pub amp_out: u32,
    pub amp_in: u32,
    /// The nodes it takes input from, in the order of its connection list.
    pub connections: Vec<u8>,
}

impl Widget {
    pub fn kind(&self) -> Kind {
        Kind::of(self.caps)
    }
    pub fn has_out_amp(&self) -> bool {
        self.caps & 1 << 2 != 0
    }
    pub fn has_in_amp(&self) -> bool {
        self.caps & 1 << 1 != 0
    }
    pub fn has_power_control(&self) -> bool {
        self.caps & 1 << 10 != 0
    }
    /// A pin that can drive an output (and is wired to something).
    pub fn is_output_pin(&self) -> bool {
        self.kind() == Kind::Pin && self.pin_caps & 1 << 4 != 0 && self.config >> 30 != 1
    }
    /// A pin that can take an input (and is wired to something).
    pub fn is_input_pin(&self) -> bool {
        self.kind() == Kind::Pin && self.pin_caps & 1 << 5 != 0 && self.config >> 30 != 1
    }
    pub fn device(&self) -> Device {
        match self.config >> 20 & 0xF {
            0 => Device::LineOut,
            1 => Device::Speaker,
            2 => Device::Headphones,
            8 => Device::LineIn,
            0xA => Device::Microphone,
            _ => Device::Other,
        }
    }
}

/// An amplifier's 0 dB step (its capabilities' offset).
pub fn zero_db(amp_caps: u32) -> u8 {
    (amp_caps & 0x7F) as u8
}

/// A widget's connection list, from its length parameter and the
/// responses to GET_CONNECTION_LIST at each offset (4 short entries or 2
/// long ones each). An entry marked as a range stands for every node from
/// the one before it.
pub fn connection_list(length: u32, mut get: impl FnMut(u8) -> u32) -> Vec<u8> {
    let long = length & 0x80 != 0;
    let count = (length & 0x7F) as usize;
    let per = if long { 2 } else { 4 };
    let (width, range_bit) = if long { (16, 0x8000u32) } else { (8, 0x80u32) };
    let mut nodes: Vec<u8> = Vec::new();
    let mut response = 0;
    for index in 0..count {
        if index % per == 0 {
            response = get(index as u8);
        }
        let entry = response >> ((index % per) * width) & ((1u32 << width) - 1);
        let node = (entry & !range_bit) as u8;
        if entry & range_bit != 0 {
            if let Some(&previous) = nodes.last() {
                nodes.extend(previous.saturating_add(1)..=node);
                continue;
            }
        }
        nodes.push(node);
    }
    nodes
}

/// A codec's audio function group and its widgets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Codec {
    pub address: u8,
    pub vendor: u32,
    pub afg: u8,
    pub widgets: Vec<Widget>,
}

/// Read a codec's tree: `send` makes a command and gives its response.
pub fn discover(address: u8, mut send: impl FnMut(u32) -> Option<u32>) -> Option<Codec> {
    let vendor = send(get_parameter(address, 0, param::VENDOR_ID))?;
    let groups = send(get_parameter(address, 0, param::NODE_COUNT))?;
    let (first, count) = ((groups >> 16 & 0xFF) as u8, (groups & 0xFF) as u8);
    let afg = (first..first.saturating_add(count))
        .find(|&node| send(get_parameter(address, node, param::FUNCTION_TYPE)).is_some_and(|t| t & 0xFF == 1))?;
    let afg_out = send(get_parameter(address, afg, param::AMP_OUT_CAPS)).unwrap_or(0);
    let afg_in = send(get_parameter(address, afg, param::AMP_IN_CAPS)).unwrap_or(0);
    let nodes = send(get_parameter(address, afg, param::NODE_COUNT))?;
    let (first, count) = ((nodes >> 16 & 0xFF) as u8, (nodes & 0xFF) as u8);
    let mut widgets = Vec::new();
    for node in first..first.saturating_add(count) {
        let caps = send(get_parameter(address, node, param::AUDIO_CAPS)).unwrap_or(0);
        let mut widget = Widget { node, caps, ..Widget::default() };
        // Amplifier capabilities of its own (bit 3), else the group's.
        let own = caps & 1 << 3 != 0;
        if widget.has_out_amp() {
            widget.amp_out = if own { send(get_parameter(address, node, param::AMP_OUT_CAPS)).unwrap_or(0) } else { afg_out };
        }
        if widget.has_in_amp() {
            widget.amp_in = if own { send(get_parameter(address, node, param::AMP_IN_CAPS)).unwrap_or(0) } else { afg_in };
        }
        if widget.kind() == Kind::Pin {
            widget.pin_caps = send(get_parameter(address, node, param::PIN_CAPS)).unwrap_or(0);
            widget.config = send(command(address, node, verb::GET_CONFIG_DEFAULT, 0)).unwrap_or(0);
        }
        if caps & 1 << 8 != 0 {
            let length = send(get_parameter(address, node, param::CONNECTION_LIST_LENGTH)).unwrap_or(0);
            widget.connections =
                connection_list(length, |offset| send(command(address, node, verb::GET_CONNECTION_LIST, offset)).unwrap_or(0));
        }
        widgets.push(widget);
    }
    Some(Codec { address, vendor, afg, widgets })
}

impl Codec {
    pub fn widget(&self, node: u8) -> Option<&Widget> {
        self.widgets.iter().find(|w| w.node == node)
    }

    /// A path from `from` back to a DAC (from first, the DAC last), the
    /// shortest, through mixers and selectors.
    fn path_to_dac(&self, from: u8) -> Option<Vec<u8>> {
        let mut paths = vec![vec![from]];
        for _ in 0..6 {
            let mut next = Vec::new();
            for path in paths {
                let last = self.widget(*path.last()?)?;
                if last.kind() == Kind::Output {
                    return Some(path);
                }
                for &source in &last.connections {
                    let usable = self.widget(source).is_some_and(|w| matches!(w.kind(), Kind::Output | Kind::Mixer | Kind::Selector));
                    if usable && !path.contains(&source) {
                        let mut longer = path.clone();
                        longer.push(source);
                        next.push(longer);
                    }
                }
            }
            if next.is_empty() {
                return None;
            }
            paths = next;
        }
        None
    }

    /// A path from the ADC `adc` back to an input pin (the ADC first, the
    /// pin last), the shortest, through mixers and selectors: line ins
    /// before microphones before other inputs.
    fn path_to_input(&self, adc: u8) -> Option<Vec<u8>> {
        let mut paths = vec![vec![adc]];
        let mut found: Vec<Vec<u8>> = Vec::new();
        for _ in 0..6 {
            let mut next = Vec::new();
            for path in paths {
                let last = self.widget(*path.last()?)?;
                for &source in &last.connections {
                    let Some(widget) = self.widget(source) else { continue };
                    if path.contains(&source) {
                        continue;
                    }
                    let mut longer = path.clone();
                    longer.push(source);
                    if widget.is_input_pin() {
                        found.push(longer);
                    } else if matches!(widget.kind(), Kind::Mixer | Kind::Selector) {
                        next.push(longer);
                    }
                }
            }
            if !found.is_empty() || next.is_empty() {
                break;
            }
            paths = next;
        }
        found.into_iter().min_by_key(|path| path.last().and_then(|&pin| self.widget(pin)).map(Widget::device))
    }

    /// The path to record from: an ADC and the input pin it takes from,
    /// a line in rather than a microphone where there is a choice.
    pub fn input_path(&self) -> Option<Vec<u8>> {
        let adcs: Vec<u8> = self.widgets.iter().filter(|w| w.kind() == Kind::Input).map(|w| w.node).collect();
        let paths: Vec<Vec<u8>> = adcs.into_iter().filter_map(|adc| self.path_to_input(adc)).collect();
        paths.into_iter().min_by_key(|path| (path.last().and_then(|&pin| self.widget(pin)).map(Widget::device), path.len()))
    }

    /// The commands that make `path` (an ADC back to a pin) record into
    /// stream `stream` (its format word `format`): the ADC given the
    /// stream, the amplifiers on the way unmuted at 0 dB, selectors
    /// switched to the path, the pin's input on.
    pub fn record_commands(&self, path: &[u8], stream: u8, format: u16) -> Vec<u32> {
        let a = self.address;
        let mut commands = vec![command(a, self.afg, verb::SET_POWER_STATE, 0)];
        for (position, &node) in path.iter().enumerate() {
            let Some(widget) = self.widget(node) else { continue };
            // The input this widget takes from the next node on the path.
            let input = path.get(position + 1).and_then(|next| widget.connections.iter().position(|c| c == next));
            if widget.has_power_control() {
                commands.push(command(a, node, verb::SET_POWER_STATE, 0));
            }
            if let Some(input) = input {
                if widget.kind() != Kind::Mixer && widget.connections.len() > 1 {
                    commands.push(command(a, node, verb::SET_CONNECTION_SELECT, input as u8));
                }
                if widget.has_in_amp() {
                    commands.push(command16(a, node, verb::SET_AMP_GAIN_MUTE, amp_payload(false, input as u8, zero_db(widget.amp_in), false)));
                }
            }
            if widget.has_out_amp() && widget.kind() != Kind::Pin {
                commands.push(command16(a, node, verb::SET_AMP_GAIN_MUTE, amp_payload(true, 0, zero_db(widget.amp_out), false)));
            }
            match widget.kind() {
                Kind::Input => {
                    commands.push(command16(a, node, verb::SET_CONVERTER_FORMAT, format));
                    commands.push(command(a, node, verb::SET_CHANNEL_STREAM, stream << 4));
                }
                Kind::Pin => {
                    // Input enable.
                    commands.push(command(a, node, verb::SET_PIN_CONTROL, 0x20));
                    if widget.has_in_amp() {
                        commands.push(command16(a, node, verb::SET_AMP_GAIN_MUTE, amp_payload(false, 0, zero_db(widget.amp_in), false)));
                    }
                }
                _ => {}
            }
        }
        commands
    }

    /// The paths to play through: from each output pin that has one to a
    /// DAC, speakers first, then headphones, then line outs.
    pub fn output_paths(&self) -> Vec<Vec<u8>> {
        let mut pins: Vec<&Widget> = self.widgets.iter().filter(|w| w.is_output_pin()).collect();
        pins.sort_by_key(|w| (w.device(), w.node));
        pins.iter().filter_map(|pin| self.path_to_dac(pin.node)).collect()
    }

    /// The commands that make `paths` play stream `stream` (its format
    /// word `format`): everything powered, the DACs given the stream, the
    /// amplifiers on the way unmuted at 0 dB, selectors switched to the
    /// path, the pins' outputs (and external amplifiers) on.
    pub fn play_commands(&self, paths: &[Vec<u8>], stream: u8, format: u16) -> Vec<u32> {
        let a = self.address;
        let mut commands = vec![command(a, self.afg, verb::SET_POWER_STATE, 0)];
        let mut done: Vec<u8> = Vec::new();
        for path in paths {
            for (position, &node) in path.iter().enumerate() {
                let Some(widget) = self.widget(node) else { continue };
                // The input this widget takes from the next node on the path.
                let input = path.get(position + 1).and_then(|next| widget.connections.iter().position(|c| c == next));
                if widget.kind() == Kind::Mixer {
                    // A mixer's inputs each have an amplifier.
                    if let (Some(input), true) = (input, widget.has_in_amp()) {
                        commands.push(command16(a, node, verb::SET_AMP_GAIN_MUTE, amp_payload(false, input as u8, zero_db(widget.amp_in), false)));
                    }
                } else if let Some(input) = input.filter(|_| widget.connections.len() > 1) {
                    commands.push(command(a, node, verb::SET_CONNECTION_SELECT, input as u8));
                }
                if done.contains(&node) {
                    continue;
                }
                done.push(node);
                if widget.has_power_control() {
                    commands.push(command(a, node, verb::SET_POWER_STATE, 0));
                }
                if widget.has_out_amp() {
                    commands.push(command16(a, node, verb::SET_AMP_GAIN_MUTE, amp_payload(true, 0, zero_db(widget.amp_out), false)));
                }
                if widget.kind() != Kind::Mixer && widget.has_in_amp() {
                    commands.push(command16(a, node, verb::SET_AMP_GAIN_MUTE, amp_payload(false, input.unwrap_or(0) as u8, zero_db(widget.amp_in), false)));
                }
                match widget.kind() {
                    Kind::Output => {
                        commands.push(command16(a, node, verb::SET_CONVERTER_FORMAT, format));
                        commands.push(command(a, node, verb::SET_CHANNEL_STREAM, stream << 4));
                    }
                    Kind::Pin => {
                        // Output enable; the headphone amplifier for
                        // headphones.
                        let control = if widget.device() == Device::Headphones { 0xC0 } else { 0x40 };
                        commands.push(command(a, node, verb::SET_PIN_CONTROL, control));
                        if widget.pin_caps & 1 << 16 != 0 {
                            commands.push(command(a, node, verb::SET_EAPD, 0x02));
                        }
                    }
                    _ => {}
                }
            }
        }
        commands
    }
}

// ── Outputs: which pin plays, and jacks (#501) ───────────────────────────

/// What a pin is as an output the user chooses: its kind and name, from
/// its configuration default (the device, bits 20..24) and capabilities
/// (HDMI bit 7, DisplayPort bit 24 of the pin capabilities).
pub fn output_kind(widget: &Widget) -> (super::outputs::Kind, &'static str) {
    use super::outputs::Kind as Out;
    let digital = matches!(widget.config >> 20 & 0xF, 4 | 5);
    if digital && widget.pin_caps & 1 << 24 != 0 {
        return (Out::DisplayPort, "DisplayPort");
    }
    if digital && widget.pin_caps & 1 << 7 != 0 {
        return (Out::Hdmi, "HDMI");
    }
    match widget.device() {
        Device::Speaker => (Out::Speakers, "Speakers"),
        Device::Headphones => (Out::Headphones, "Headphones"),
        Device::LineOut => (Out::LineOut, "Line out"),
        _ if digital => (Out::LineOut, "Digital out"),
        _ => (Out::LineOut, "Output"),
    }
}

/// Whether the codec can tell if something is plugged into the pin: it
/// senses presence (capability bit 2), the configuration does not say
/// to ignore it (bit 8, "jack detect override"), and it is a jack rather
/// than a fixed device (connectivity, bits 30..32: 0 jack, 2 fixed, 3
/// both).
pub fn senses_presence(widget: &Widget) -> bool {
    widget.pin_caps & 1 << 2 != 0 && widget.config & 1 << 8 == 0 && widget.config >> 30 != 2
}

/// Whether a presence sense needs EXECUTE_PIN_SENSE first (capability
/// bit 3, "trigger required").
pub fn sense_needs_trigger(widget: &Widget) -> bool {
    widget.pin_caps & 1 << 3 != 0
}

/// GET_PIN_SENSE's answer: something is plugged in.
pub fn sensed(response: u32) -> bool {
    response & 1 << 31 != 0
}

/// An output's id: the codec's address and the pin's node.
pub fn output_id(codec: u8, pin: u8) -> String {
    format!("hda:{codec}:{pin:02x}")
}

impl Codec {
    /// The outputs the user can choose among: one per output pin with a
    /// path (`output_paths`'s order), named by kind, a second of a kind
    /// numbered ("Line out 2"), present unless its jack can say it is
    /// empty (the driver then asks it).
    pub fn outputs(&self, paths: &[Vec<u8>], device: &str) -> Vec<(u8, super::outputs::Output)> {
        let mut outputs: Vec<(u8, super::outputs::Output)> = Vec::new();
        for path in paths {
            let Some(widget) = path.first().and_then(|&pin| self.widget(pin)) else { continue };
            let (kind, name) = output_kind(widget);
            let same = outputs.iter().filter(|(_, o)| o.kind == kind).count();
            let name = if same == 0 { name.to_owned() } else { format!("{name} {}", same + 1) };
            let output = super::outputs::Output { id: output_id(self.address, widget.node), name, device: device.to_owned(), kind, present: true };
            outputs.push((widget.node, output));
        }
        outputs
    }

    /// The commands that make only `pin` of `pins` play: its output on
    /// (headphones' amplifier too), every other's off. The DACs, mixers
    /// and selectors stay as `play_commands` set them, so the stream goes
    /// on without a break.
    pub fn route_commands(&self, pins: &[u8], pin: Option<u8>) -> Vec<u32> {
        pins.iter()
            .filter_map(|&node| self.widget(node))
            .map(|widget| {
                let control = match (Some(widget.node) == pin, widget.device()) {
                    (false, _) => 0,
                    (true, Device::Headphones) => 0xC0,
                    (true, _) => 0x40,
                };
                command(self.address, widget.node, verb::SET_PIN_CONTROL, control)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::std::collections::HashMap;

    #[test]
    fn commands_put_codec_node_verb_and_payload_in_their_bits() {
        assert_eq!(command(0, 0, verb::GET_PARAMETER, param::VENDOR_ID), 0x000F_0000);
        assert_eq!(get_parameter(2, 0x14, param::PIN_CAPS), 0x214F_000C);
        assert_eq!(command(1, 3, verb::SET_PIN_CONTROL, 0x40), 0x1037_0740);
        assert_eq!(command16(0, 2, verb::SET_CONVERTER_FORMAT, 0x0011), 0x0022_0011);
        // Out of range fields are cut to their width.
        assert_eq!(command(0x1F, 0xFF, 0xFFFF, 0), 0xF7FF_FF00);
    }

    #[test]
    fn amplifier_payloads() {
        // Output, both channels, 0 dB at step 0x4A, unmuted.
        assert_eq!(amp_payload(true, 0, 0x4A, false), 0xB04A);
        // Input 2 muted.
        assert_eq!(amp_payload(false, 2, 0, true), 0x7280);
    }

    #[test]
    fn stream_formats() {
        // 48 kHz, 16-bit, stereo: the base rate as it is.
        assert_eq!(stream_format(48_000, 16, 2), Some(0x0011));
        assert_eq!(stream_format(44_100, 16, 2), Some(0x4011));
        // 96 kHz is 48 times 2; 8 kHz is 48 divided by 6; 22.05 is 44.1 / 2.
        assert_eq!(stream_format(96_000, 24, 2), Some(0x0831));
        assert_eq!(stream_format(8_000, 8, 1), Some(0x0500));
        assert_eq!(stream_format(22_050, 32, 8), Some(0x4147));
        assert_eq!(stream_format(12_345, 16, 2), None);
        assert_eq!(stream_format(48_000, 12, 2), None);
    }

    #[test]
    fn controller_layout() {
        // QEMU's ICH6 controller: 4 input, 4 output streams, 64-bit.
        let gcap = 0x4401;
        assert_eq!(output_streams(gcap), 4);
        assert_eq!(output_stream(gcap, 0), 0x100);
        assert_eq!(output_stream(gcap, 1), 0x120);
        assert_eq!(ring_size(0x42), (2, 256));
        assert_eq!(ring_size(0x21), (1, 16));
        assert_eq!(ring_size(0x10), (0, 2));
        let entry = bdl_entry(0x1234_5678_9000, 4096, true);
        assert_eq!(&entry[..8], &0x1234_5678_9000u64.to_le_bytes());
        assert_eq!(&entry[8..], &[0, 0x10, 0, 0, 1, 0, 0, 0]);
        assert_eq!(rirb_entry(&[0x34, 0x12, 0, 0, 0x12, 0, 0, 0]), (0x1234, true, 2));
    }

    #[test]
    fn connection_lists_short_long_and_ranges() {
        // Short form: four nodes a response.
        let short = |offset: u8| match offset {
            0 => 0x0D0C_0B0A,
            4 => 0x0000_000E,
            _ => panic!("offset {offset}"),
        };
        assert_eq!(connection_list(5, short), vec![0x0A, 0x0B, 0x0C, 0x0D, 0x0E]);
        // Long form: two a response.
        assert_eq!(connection_list(0x80 | 2, |_| 0x0021_0020), vec![0x20, 0x21]);
        // 0x02, then a range up to 0x05.
        assert_eq!(connection_list(2, |_| 0x0000_8502), vec![2, 3, 4, 5]);
    }

    /// A codec answering as a table of nodes does: (caps, pin caps, config,
    /// connections).
    struct FakeCodec {
        nodes: HashMap<u8, (u32, u32, u32, Vec<u8>)>,
        afg_amp: u32,
        sent: Vec<u32>,
    }

    impl FakeCodec {
        fn answer(&mut self, command: u32) -> Option<u32> {
            self.sent.push(command);
            let node = (command >> 20 & 0x7F) as u8;
            let verb = (command >> 8 & 0xFFF) as u16;
            let payload = (command & 0xFF) as u8;
            let mut ids: Vec<u8> = self.nodes.keys().copied().collect();
            ids.sort();
            Some(match (node, verb, payload) {
                (0, verb::GET_PARAMETER, param::VENDOR_ID) => 0x1AF4_0022,
                (0, verb::GET_PARAMETER, param::NODE_COUNT) => 0x0001_0001,
                (1, verb::GET_PARAMETER, param::FUNCTION_TYPE) => 0x0000_0001,
                // Nodes are numbered without gaps (those not in the table are
                // vendor-defined widgets).
                (1, verb::GET_PARAMETER, param::NODE_COUNT) => (ids[0] as u32) << 16 | (ids[ids.len() - 1] - ids[0] + 1) as u32,
                (1, verb::GET_PARAMETER, param::AMP_OUT_CAPS | param::AMP_IN_CAPS) => self.afg_amp,
                (n, verb::GET_PARAMETER, param::AUDIO_CAPS) => self.nodes.get(&n).map_or(0x00F0_0000, |n| n.0),
                (n, verb::GET_PARAMETER, param::PIN_CAPS) => self.nodes.get(&n)?.1,
                (n, verb::GET_CONFIG_DEFAULT, _) => self.nodes.get(&n)?.2,
                (n, verb::GET_PARAMETER, param::CONNECTION_LIST_LENGTH) => self.nodes.get(&n)?.3.len() as u32,
                (n, verb::GET_CONNECTION_LIST, offset) => {
                    let list = &self.nodes.get(&n)?.3;
                    list.iter().skip(offset as usize).take(4).enumerate().fold(0, |acc, (i, &c)| acc | (c as u32) << (8 * i))
                }
                _ => 0,
            })
        }
    }

    const DAC: u32 = 0x0000_0005 | 1 << 2 | 1 << 10; // output, stereo, out amp, power
    const MIXER: u32 = 0x0020_0100 | 1 << 1; // mixer with a list and input amps
    const SELECTOR: u32 = 0x0030_0100;
    const PIN: u32 = 0x0040_0100 | 1 << 2;
    const PIN_OUT: u32 = 1 << 4;
    const EAPD: u32 = 1 << 16;

    /// QEMU's hda-duplex: a DAC, a line out pin straight from it, an ADC
    /// and a line in pin.
    fn duplex() -> FakeCodec {
        let nodes = HashMap::from([
            (2, (DAC, 0, 0, vec![])),
            (3, (PIN, PIN_OUT, 0x0101_4010, vec![2])),          // line out, a jack
            (4, (0x0010_0101, 0, 0, vec![5])),                  // ADC
            (5, (0x0040_0000, 1 << 5, 0x00A1_0020, vec![])),    // line in
        ]);
        FakeCodec { nodes, afg_amp: 0x804A_4A4A, sent: Vec::new() }
    }

    #[test]
    fn a_codec_tree_is_read() {
        let mut fake = duplex();
        let codec = discover(0, |c| fake.answer(c)).expect("a codec");
        assert_eq!((codec.vendor, codec.afg, codec.widgets.len()), (0x1AF4_0022, 1, 4));
        let dac = codec.widget(2).unwrap();
        assert_eq!((dac.kind(), dac.amp_out), (Kind::Output, 0x804A_4A4A), "the group's amplifier");
        let pin = codec.widget(3).unwrap();
        assert_eq!((pin.kind(), pin.connections.clone(), pin.device()), (Kind::Pin, vec![2], Device::LineOut));
        assert!(pin.is_output_pin());
        assert!(!codec.widget(5).unwrap().is_output_pin());
        assert_eq!(codec.output_paths(), vec![vec![3, 2]]);
    }

    #[test]
    fn the_duplex_codec_is_set_up_to_play() {
        let mut fake = duplex();
        let codec = discover(0, |c| fake.answer(c)).unwrap();
        let commands = codec.play_commands(&codec.output_paths(), 1, 0x0011);
        assert_eq!(
            commands,
            vec![
                command(0, 1, verb::SET_POWER_STATE, 0),
                command16(0, 3, verb::SET_AMP_GAIN_MUTE, 0xB04A), // the pin's output amplifier
                command(0, 3, verb::SET_PIN_CONTROL, 0x40),
                command(0, 2, verb::SET_POWER_STATE, 0),
                command16(0, 2, verb::SET_AMP_GAIN_MUTE, 0xB04A),
                command16(0, 2, verb::SET_CONVERTER_FORMAT, 0x0011),
                command(0, 2, verb::SET_CHANNEL_STREAM, 0x10),
            ]
        );
    }

    /// A laptop-like codec: speakers through a mixer, headphones through a
    /// selector choosing between two DACs, an unconnected pin.
    fn laptop() -> FakeCodec {
        let nodes = HashMap::from([
            (0x02, (DAC, 0, 0, vec![])),
            (0x03, (DAC, 0, 0, vec![])),
            (0x0C, (MIXER, 0, 0, vec![0x0B, 0x02])),
            (0x0B, (MIXER, 0, 0, vec![])), // the analogue loopback, a dead end
            (0x0D, (SELECTOR, 0, 0, vec![0x02, 0x03])),
            (0x14, (PIN, PIN_OUT | EAPD, 0x9017_0110, vec![0x0C])), // speaker, fixed
            (0x21, (PIN, PIN_OUT, 0x0221_4020, vec![0x0D])),        // headphones, a jack
            (0x1B, (PIN, PIN_OUT, 0x4000_0000 | 0x0001_0000, vec![0x0C])), // no connection
        ]);
        FakeCodec { nodes, afg_amp: 0x0003_2727, sent: Vec::new() }
    }

    #[test]
    fn speakers_come_before_headphones_and_unwired_pins_are_left_out() {
        let mut fake = laptop();
        let codec = discover(0, |c| fake.answer(c)).unwrap();
        assert_eq!(codec.output_paths(), vec![vec![0x14, 0x0C, 0x02], vec![0x21, 0x0D, 0x02]]);
        let commands = codec.play_commands(&codec.output_paths(), 3, 0x0011);
        // The mixer's input from the DAC (its second) unmuted at 0 dB.
        assert!(commands.contains(&command16(0, 0x0C, verb::SET_AMP_GAIN_MUTE, amp_payload(false, 1, 0x27, false))));
        // The selector switched to the DAC (its first input).
        assert!(commands.contains(&command(0, 0x0D, verb::SET_CONNECTION_SELECT, 0)));
        // The speaker's external amplifier on; the headphone amplifier on.
        assert!(commands.contains(&command(0, 0x14, verb::SET_EAPD, 2)));
        assert!(commands.contains(&command(0, 0x21, verb::SET_PIN_CONTROL, 0xC0)));
        // The DAC set up once, with stream 3.
        let formats = commands.iter().filter(|&&c| c == command16(0, 2, verb::SET_CONVERTER_FORMAT, 0x0011)).count();
        assert_eq!(formats, 1);
        assert!(commands.contains(&command(0, 2, verb::SET_CHANNEL_STREAM, 0x30)));
    }

    #[test]
    fn the_duplex_codec_records_from_its_line_in() {
        let mut fake = duplex();
        // QEMU's input pin is a line in; its ADC has an input amplifier.
        fake.nodes.insert(5, (0x0040_0000, 1 << 5, 0x0081_0020, vec![]));
        fake.nodes.insert(4, (0x0010_0101 | 1 << 1, 0, 0, vec![5]));
        let codec = discover(0, |c| fake.answer(c)).unwrap();
        assert!(codec.widget(5).unwrap().is_input_pin());
        assert_eq!(codec.widget(5).unwrap().device(), Device::LineIn);
        assert!(!codec.widget(3).unwrap().is_input_pin());
        let path = codec.input_path().expect("a path");
        assert_eq!(path, vec![4, 5]);
        assert_eq!(
            codec.record_commands(&path, 2, 0x0011),
            vec![
                command(0, 1, verb::SET_POWER_STATE, 0),
                command16(0, 4, verb::SET_AMP_GAIN_MUTE, 0x704A), // the ADC's input 0, unmuted at 0 dB
                command16(0, 4, verb::SET_CONVERTER_FORMAT, 0x0011),
                command(0, 4, verb::SET_CHANNEL_STREAM, 0x20),
                command(0, 5, verb::SET_PIN_CONTROL, 0x20),
            ]
        );
        assert_eq!((input_streams(0x4401), input_stream(0), input_stream(3)), (4, 0x80, 0xE0));
    }

    #[test]
    fn a_line_in_through_a_selector_is_chosen_over_the_microphone() {
        // ADC 0x08 takes a selector 0x23 choosing between a microphone
        // (0x18) and a line in (0x1A); ADC 0x09 takes the microphone only.
        let nodes = HashMap::from([
            (0x08, (0x0010_0101, 0, 0, vec![0x23])),
            (0x09, (0x0010_0101, 0, 0, vec![0x18])),
            (0x23, (SELECTOR, 0, 0, vec![0x18, 0x1A])),
            (0x18, (0x0040_0000, 1 << 5, 0x04A1_1030, vec![])),
            (0x1A, (0x0040_0000, 1 << 5, 0x0181_3040, vec![])),
            (0x14, (PIN, PIN_OUT, 0x9017_0110, vec![0x0C])),
            (0x0C, (DAC, 0, 0, vec![])),
        ]);
        let mut fake = FakeCodec { nodes, afg_amp: 0x0003_2727, sent: Vec::new() };
        let codec = discover(0, |c| fake.answer(c)).unwrap();
        let path = codec.input_path().unwrap();
        assert_eq!(path, vec![0x08, 0x23, 0x1A]);
        let commands = codec.record_commands(&path, 1, 0x0011);
        // The selector switched to the line in (its second input).
        assert!(commands.contains(&command(0, 0x23, verb::SET_CONNECTION_SELECT, 1)));
        // A codec with no input pin has nothing to record from.
        let mut fake = laptop();
        assert_eq!(discover(0, |c| fake.answer(c)).unwrap().input_path(), None);
    }

    #[test]
    fn a_codec_without_an_audio_group_is_none() {
        let mut fake = duplex();
        let codec = discover(0, |c| {
            if c == get_parameter(0, 1, param::FUNCTION_TYPE) {
                Some(2) // a modem
            } else {
                fake.answer(c)
            }
        });
        assert!(codec.is_none());
    }

    #[test]
    fn each_output_pin_is_an_output_named_by_its_kind() {
        use crate::audio::outputs::Kind as Out;
        let mut fake = laptop();
        // A second jack, a line out, sensing presence and needing a
        // trigger; an HDMI pin.
        fake.nodes.insert(0x1A, (PIN, PIN_OUT | 1 << 2 | 1 << 3, 0x0101_4030, vec![0x0C]));
        fake.nodes.insert(0x1C, (PIN, PIN_OUT | 1 << 2, 0x0101_4040, vec![0x0C]));
        fake.nodes.insert(0x05, (PIN, PIN_OUT | 1 << 7 | 1 << 2, 0x1856_0010, vec![0x03]));
        let codec = discover(0, |c| fake.answer(c)).unwrap();
        let outputs = codec.outputs(&codec.output_paths(), "HD Audio");
        let named: Vec<(u8, String, Out, String)> = outputs.iter().map(|(pin, o)| (*pin, o.id.clone(), o.kind, o.label())).collect();
        assert_eq!(
            named,
            [
                (0x14, "hda:0:14".into(), Out::Speakers, "Speakers (HD Audio)".into()),
                (0x21, "hda:0:21".into(), Out::Headphones, "Headphones (HD Audio)".into()),
                (0x1A, "hda:0:1a".into(), Out::LineOut, "Line out (HD Audio)".into()),
                (0x1C, "hda:0:1c".into(), Out::LineOut, "Line out 2 (HD Audio)".into()),
                (0x05, "hda:0:05".into(), Out::Hdmi, "HDMI (HD Audio)".into()),
            ]
        );
        // The internal speaker cannot be unplugged; the headphone jack
        // here senses nothing; the line out does, after a trigger.
        assert!(!senses_presence(codec.widget(0x14).unwrap()));
        assert!(!senses_presence(codec.widget(0x21).unwrap()));
        assert!(senses_presence(codec.widget(0x1A).unwrap()) && sense_needs_trigger(codec.widget(0x1A).unwrap()));
        assert!(senses_presence(codec.widget(0x1C).unwrap()) && !sense_needs_trigger(codec.widget(0x1C).unwrap()));
        // A jack whose configuration says not to trust its sense.
        let mut ignored = codec.widget(0x1C).unwrap().clone();
        ignored.config |= 1 << 8;
        assert!(!senses_presence(&ignored));
        assert!(sensed(0x8000_0000) && sensed(0xC000_0000) && !sensed(0x4000_0000));
        assert_eq!(command(0, 0x1A, verb::GET_PIN_SENSE, 0), 0x01AF_0900);
        // DisplayPort beats HDMI where a pin has both.
        let mut dp = codec.widget(0x05).unwrap().clone();
        dp.pin_caps |= 1 << 24;
        assert_eq!(output_kind(&dp), (Out::DisplayPort, "DisplayPort"));
    }

    #[test]
    fn routing_turns_on_the_chosen_pin_only() {
        let mut fake = laptop();
        let codec = discover(0, |c| fake.answer(c)).unwrap();
        let pins = [0x14, 0x21];
        assert_eq!(
            codec.route_commands(&pins, Some(0x21)),
            [command(0, 0x14, verb::SET_PIN_CONTROL, 0), command(0, 0x21, verb::SET_PIN_CONTROL, 0xC0)]
        );
        assert_eq!(
            codec.route_commands(&pins, Some(0x14)),
            [command(0, 0x14, verb::SET_PIN_CONTROL, 0x40), command(0, 0x21, verb::SET_PIN_CONTROL, 0)]
        );
        assert_eq!(codec.route_commands(&pins, None), [command(0, 0x14, verb::SET_PIN_CONTROL, 0), command(0, 0x21, verb::SET_PIN_CONTROL, 0)]);
    }
}
