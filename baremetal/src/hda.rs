//! Intel High Definition Audio: the sound of most PCs (and QEMU's
//! `intel-hda`). The controller is reset, its codecs found through the
//! command ring (CORB) and response ring (RIRB), the first codec with an
//! output path set up (`otw_vm::audio::hda`: the widgets, the path, the
//! commands), and one output stream started on a cyclic buffer of eight
//! pieces (a buffer descriptor list). A task of its own then keeps the
//! buffer filled from the system's mixer a little ahead of where the
//! controller plays (its link position), polled: no interrupts.
//!
//! Where the codec has an input (a line in or microphone, through an
//! ADC: QEMU's hda-duplex has a line in), an input stream records into a
//! cyclic buffer of its own, and the same task hands what the controller
//! has written (up to its link position) to the system's recorder
//! (`otw_vm::audio::input`), which programs record from.
//!
//! Every output pin with a path is an output of its own in the mixer
//! (`otw_vm::audio::outputs`, #501): the speakers, the headphone jack, a
//! line out. All of them are set up to play the one stream; only the
//! pin of the output chosen (by the user, or by a plug going in or out)
//! has its output turned on. Jacks that sense a plug are asked four
//! times a second (polled, as the rest: no unsolicited responses).

use alloc::vec::Vec;

use otw_vm::audio::hda::{self, sd};

use crate::disk::DmaBuffer;
use crate::nic::{delay_us, wait_for, Registers};
use crate::{log, pci, sched};

/// The cyclic buffer: 16 KiB, 4096 frames of 16-bit stereo (85 ms), in
/// eight pieces.
const RING: usize = 16 * 1024;
const PIECES: usize = 8;
const FRAME: usize = 4;
/// How far ahead of the controller the buffer is kept filled: 30 ms.
const AHEAD: usize = 1440 * FRAME;
/// The streams' numbers (their tags on the link): any of 1–15.
const STREAM: u8 = 1;
const INPUT_STREAM: u8 = 2;

struct Controller {
    regs: Registers,
    corb: DmaBuffer,
    rirb: DmaBuffer,
    corb_entries: usize,
    rirb_entries: usize,
    /// The last RIRB entry read.
    rirb_read: usize,
}

impl Controller {
    /// Reset the controller and start its command and response rings.
    fn start(regs: Registers) -> Option<Self> {
        // Into reset and out again; the codecs then announce themselves.
        regs.w32(hda::GCTL, regs.r32(hda::GCTL) & !1);
        if !wait_for(100_000, || regs.r32(hda::GCTL) & 1 == 0) {
            log!("OTW kernel: HD Audio: the controller does not go into reset");
        }
        delay_us(200);
        regs.w32(hda::GCTL, regs.r32(hda::GCTL) | 1);
        if !wait_for(100_000, || regs.r32(hda::GCTL) & 1 != 0) {
            log!("OTW kernel: HD Audio: the controller does not come out of reset");
            return None;
        }
        delay_us(2000);
        regs.w32(hda::INTCTL, 0);

        // The command ring (CORB).
        regs.w8(hda::CORBCTL, 0);
        wait_for(10_000, || regs.r8(hda::CORBCTL) & 2 == 0);
        let (code, corb_entries) = hda::ring_size(regs.r8(hda::CORBSIZE));
        regs.w8(hda::CORBSIZE, (regs.r8(hda::CORBSIZE) & !3) | code);
        let corb = DmaBuffer::new(corb_entries * 4);
        regs.w32(hda::CORBLBASE, corb.address() as u32);
        regs.w32(hda::CORBUBASE, (corb.address() >> 32) as u32);
        regs.w16(hda::CORBWP, 0);
        // Reset the read pointer: set the bit, see it set, clear it.
        regs.w16(hda::CORBRP, 1 << 15);
        wait_for(10_000, || regs.r16(hda::CORBRP) & 1 << 15 != 0);
        regs.w16(hda::CORBRP, 0);
        wait_for(10_000, || regs.r16(hda::CORBRP) & 1 << 15 == 0);
        regs.w8(hda::CORBCTL, 2);

        // The response ring (RIRB).
        regs.w8(hda::RIRBCTL, 0);
        wait_for(10_000, || regs.r8(hda::RIRBCTL) & 2 == 0);
        let (code, rirb_entries) = hda::ring_size(regs.r8(hda::RIRBSIZE));
        regs.w8(hda::RIRBSIZE, (regs.r8(hda::RIRBSIZE) & !3) | code);
        let rirb = DmaBuffer::new(rirb_entries * 8);
        regs.w32(hda::RIRBLBASE, rirb.address() as u32);
        regs.w32(hda::RIRBUBASE, (rirb.address() >> 32) as u32);
        regs.w16(hda::RIRBWP, 1 << 15);
        // A response count flag (no interrupt reaches the CPU: INTCTL is 0)
        // that `send` clears; QEMU's controller stops taking commands at
        // the count until it is cleared.
        regs.w16(hda::RINTCNT, 0xFF);
        regs.w8(hda::RIRBCTL, 3);
        Some(Self { regs, corb, rirb, corb_entries, rirb_entries, rirb_read: 0 })
    }

    /// Send a command and wait for its response.
    fn send(&mut self, command: u32) -> Option<u32> {
        let regs = self.regs;
        // The response count flag cleared first, so the controller takes
        // the command.
        regs.w8(hda::RIRBSTS, 0x5);
        let write = (regs.r16(hda::CORBWP) as usize & 0xFF) + 1;
        let write = write % self.corb_entries;
        unsafe { core::ptr::write_volatile((self.corb.pointer as *mut u32).add(write), command) };
        crate::arch::dma_wmb();
        regs.w16(hda::CORBWP, write as u16);
        loop {
            let entries = self.rirb_entries;
            if !wait_for(20_000, || regs.r16(hda::RIRBWP) as usize & 0xFF != self.rirb_read) {
                return None;
            }
            crate::arch::dma_rmb();
            self.rirb_read = (self.rirb_read + 1) % entries;
            let at = self.rirb_read * 8;
            let bytes: [u8; 8] = unsafe { core::ptr::read_volatile(self.rirb.pointer.add(at) as *const [u8; 8]) };
            regs.w8(hda::RIRBSTS, 0x5);
            let (response, unsolicited, _) = hda::rirb_entry(&bytes);
            if !unsolicited {
                return Some(response);
            }
        }
    }
}

/// An output stream playing the cyclic buffer.
struct Output {
    regs: Registers,
    /// The stream descriptor's registers.
    at: u32,
    ring: DmaBuffer,
    /// The BDL; kept while the controller reads it.
    _list: DmaBuffer,
    /// Where in the ring the next frames go.
    write: usize,
}

/// Set up stream descriptor `at` on a cyclic buffer of `PIECES` pieces
/// with stream number `tag`, and start it: the buffer and its list.
fn start_stream(regs: Registers, at: u32, format: u16, tag: u8) -> (DmaBuffer, DmaBuffer) {
    // Reset the stream descriptor.
    regs.w8(at + sd::CTL, sd::CTL_RESET as u8);
    wait_for(10_000, || regs.r8(at + sd::CTL) & 1 != 0);
    regs.w8(at + sd::CTL, 0);
    wait_for(10_000, || regs.r8(at + sd::CTL) & 1 == 0);
    let ring = DmaBuffer::new(RING);
    let list = DmaBuffer::new(PIECES * 16);
    let piece = RING / PIECES;
    for i in 0..PIECES {
        let entry = hda::bdl_entry(ring.address() + (i * piece) as u64, piece as u32, false);
        unsafe { core::ptr::copy_nonoverlapping(entry.as_ptr(), list.pointer.add(i * 16), 16) };
    }
    regs.w32(at + sd::BDPL, list.address() as u32);
    regs.w32(at + sd::BDPU, (list.address() >> 32) as u32);
    regs.w32(at + sd::CBL, RING as u32);
    regs.w16(at + sd::LVI, (PIECES - 1) as u16);
    regs.w16(at + sd::FMT, format);
    // The stream number in the top half of the control's third byte.
    regs.w8(at + sd::CTL + 2, tag << 4);
    crate::arch::dma_wmb();
    regs.w8(at + sd::CTL, sd::CTL_RUN as u8);
    (ring, list)
}

impl Output {
    fn start(regs: Registers, at: u32, format: u16) -> Self {
        // Silence to start with (the buffer is zeroed), as far ahead as
        // the buffer is kept.
        let (ring, list) = start_stream(regs, at, format, STREAM);
        Self { regs, at, ring, _list: list, write: AHEAD }
    }

    /// Where the controller is playing, in the ring.
    fn position(&self) -> usize {
        self.regs.r32(self.at + sd::LPIB) as usize % RING
    }

    /// Fill the ring from the mixer up to AHEAD past where the controller
    /// plays.
    fn fill(&mut self, samples: &mut Vec<i16>) {
        let play = self.position();
        let mut ahead = (self.write + RING - play) % RING;
        if ahead > AHEAD + RING / PIECES {
            // The controller got past what was written (the task was
            // late): go on from where it plays.
            self.write = (play + FRAME * 64) % RING;
            ahead = FRAME * 64;
        }
        let need = AHEAD.saturating_sub(ahead) / FRAME * FRAME;
        if need == 0 {
            return;
        }
        samples.clear();
        samples.resize(need / 2, 0);
        otw_vm::audio::mixer::with(|mixer| mixer.render_i16(samples));
        let bytes: &[u8] = unsafe { core::slice::from_raw_parts(samples.as_ptr() as *const u8, need) };
        let first = need.min(RING - self.write);
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr(), self.ring.pointer.add(self.write), first);
            core::ptr::copy_nonoverlapping(bytes[first..].as_ptr(), self.ring.pointer, need - first);
        }
        crate::arch::dma_wmb();
        self.write = (self.write + need) % RING;
    }
}

/// An input stream recording into its cyclic buffer.
struct Input {
    regs: Registers,
    at: u32,
    ring: DmaBuffer,
    _list: DmaBuffer,
    /// Where in the ring the next frames to hand on are.
    read: usize,
    /// Frames handed to the recorder, for the log.
    taken: u64,
}

impl Input {
    fn start(regs: Registers, at: u32, format: u16) -> Self {
        let (ring, list) = start_stream(regs, at, format, INPUT_STREAM);
        Self { regs, at, ring, _list: list, read: 0, taken: 0 }
    }

    /// Hand what the controller has written since the last time to the
    /// recorder.
    fn drain(&mut self, samples: &mut Vec<i16>) {
        let written = self.regs.r32(self.at + sd::LPIB) as usize % RING / FRAME * FRAME;
        let count = (written + RING - self.read) % RING;
        if count == 0 {
            return;
        }
        crate::arch::dma_rmb();
        samples.clear();
        let mut at = self.read;
        let mut left = count;
        while left > 0 {
            let n = left.min(RING - at);
            let piece = unsafe { core::slice::from_raw_parts(self.ring.pointer.add(at) as *const i16, n / 2) };
            samples.extend_from_slice(piece);
            at = (at + n) % RING;
            left -= n;
        }
        self.read = written;
        self.taken += (count / FRAME) as u64;
        otw_vm::audio::input::with(|recorder| recorder.push_i16(samples));
    }
}

/// Find an HD Audio controller with a codec to play through, set it up,
/// and start the task that feeds it; whether one was found.
pub fn start(devices: &[pci::Device]) -> bool {
    for device in devices.iter().filter(|d| d.class == 0x04 && d.subclass == 0x03) {
        let at = alloc::format!("{:02x}:{:02x}.{}", device.bus, device.slot, device.function);
        let Some(regs) = Registers::of(device) else { continue };
        device.enable();
        let Some(mut controller) = Controller::start(regs) else { continue };
        let codecs = regs.r16(hda::STATESTS);
        let gcap = regs.r16(hda::GCAP);
        log!("OTW kernel: HD Audio controller {:04x}:{:04x} at {at}: codecs {codecs:#x}, capabilities {gcap:#06x}", device.vendor, device.device);
        if hda::output_streams(gcap) == 0 {
            log!("OTW kernel: HD Audio: no output streams");
            continue;
        }
        let mut chosen = None;
        for address in (0..15u8).filter(|a| codecs & 1 << a != 0) {
            let Some(codec) = hda::discover(address, |command| controller.send(command)) else {
                log!("OTW kernel: HD Audio: codec {address} does not answer");
                continue;
            };
            let paths = codec.output_paths();
            log!(
                "OTW kernel: HD Audio: codec {address}: {:08x}, {} widgets, output paths {:?}",
                codec.vendor,
                codec.widgets.len(),
                paths
            );
            if !paths.is_empty() {
                chosen = Some((codec, paths));
                break;
            }
        }
        let Some((codec, paths)) = chosen else { continue };
        let format = hda::stream_format(otw_vm::audio::mixer::RATE, 16, 2).unwrap_or(0x11);
        for command in codec.play_commands(&paths, STREAM, format) {
            if controller.send(command).is_none() {
                log!("OTW kernel: HD Audio: command {command:#010x} got no response");
            }
        }
        let output = Output::start(regs, hda::output_stream(gcap, 0), format);
        // Each output pin is an output the user chooses among (#501),
        // plugged in as its jack says.
        let mut jacks = Jacks::new(&codec, &paths);
        jacks.sense(&mut controller, true);
        otw_vm::audio::mixer::with(|mixer| {
            mixer.attach_hardware("HD Audio");
            for output in &jacks.outputs {
                mixer.add_output(output.clone());
            }
        });
        jacks.route(&mut controller);
        // Recording, where the codec has an input and the controller an
        // input stream.
        let mut input = None;
        match codec.input_path() {
            Some(path) if hda::input_streams(gcap) > 0 => {
                log!("OTW kernel: HD Audio: recording from {path:?}");
                for command in codec.record_commands(&path, INPUT_STREAM, format) {
                    if controller.send(command).is_none() {
                        log!("OTW kernel: HD Audio: command {command:#010x} got no response");
                    }
                }
                input = Some(Input::start(regs, hda::input_stream(0), format));
                otw_vm::audio::input::with(|recorder| recorder.attach_hardware("HD Audio"));
            }
            _ => log!("OTW kernel: HD Audio: no input to record from"),
        }
        sched::spawn(move || run(controller, output, input, jacks));
        return true;
    }
    false
}

/// The output pins (#501): which output each is, which of them sense a
/// plug, and the one playing.
struct Jacks {
    codec: hda::Codec,
    pins: Vec<u8>,
    outputs: Vec<otw_vm::audio::outputs::Output>,
    /// The pin whose output is on now (None: not routed yet, or none).
    routed: Option<Option<u8>>,
}

impl Jacks {
    fn new(codec: &hda::Codec, paths: &[Vec<u8>]) -> Self {
        let (pins, outputs) = codec.outputs(paths, "HD Audio").into_iter().unzip();
        Self { codec: codec.clone(), pins, outputs, routed: None }
    }

    /// Ask the jacks that can tell whether something is plugged in; tell
    /// the mixer what changed (not at the start: the outputs are not
    /// offered yet).
    fn sense(&mut self, controller: &mut Controller, first: bool) {
        let address = self.codec.address;
        for (pin, output) in self.pins.iter().zip(self.outputs.iter_mut()) {
            let Some(widget) = self.codec.widget(*pin).filter(|w| hda::senses_presence(w)) else { continue };
            if hda::sense_needs_trigger(widget) {
                controller.send(hda::command(address, *pin, hda::verb::EXECUTE_PIN_SENSE, 0));
            }
            let Some(answer) = controller.send(hda::command(address, *pin, hda::verb::GET_PIN_SENSE, 0)) else { continue };
            let present = hda::sensed(answer);
            if present != output.present || first {
                if !first {
                    log!("OTW kernel: HD Audio: {} {}", output.label(), if present { "plugged in" } else { "unplugged" });
                }
                output.present = present;
                if !first {
                    otw_vm::audio::mixer::with(|mixer| mixer.plug(&output.id, present));
                }
            }
        }
    }

    /// Turn on the pin of the output the mixer plays through, and the
    /// others off, when that changed.
    fn route(&mut self, controller: &mut Controller) {
        let outputs = &self.outputs;
        let index = otw_vm::audio::mixer::with(|mixer| mixer.outputs.current_id().and_then(|id| outputs.iter().position(|o| o.id == id)));
        let pin = index.map(|index| self.pins[index]);
        if self.routed == Some(pin) {
            return;
        }
        self.routed = Some(pin);
        for command in self.codec.route_commands(&self.pins, pin) {
            controller.send(command);
        }
    }
}

/// How often the jacks are asked: every this many turns of the task
/// (each 2 ms), a quarter of a second.
const SENSE_EVERY: u32 = 125;

/// The task: keep the output buffer filled, hand on what the input
/// recorded, follow the jacks and the output chosen.
fn run(mut controller: Controller, mut output: Output, mut input: Option<Input>, mut jacks: Jacks) {
    let mut samples = Vec::with_capacity(AHEAD / 2);
    let mut recorded = Vec::with_capacity(RING / 2);
    let mut logged = false;
    let mut turn = 0u32;
    loop {
        turn = turn.wrapping_add(1);
        if turn % SENSE_EVERY == 0 {
            jacks.sense(&mut controller, false);
        }
        // The output chosen in the panel plays at once.
        jacks.route(&mut controller);
        output.fill(&mut samples);
        if let Some(input) = input.as_mut() {
            input.drain(&mut recorded);
            // Once, that the input moves: what a bare-metal check looks for.
            if !logged && input.taken >= otw_vm::audio::mixer::RATE as u64 {
                logged = true;
                log!("OTW kernel: HD Audio: the input records ({} frames)", input.taken);
            }
        }
        sched::sleep_us(2_000);
    }
}
