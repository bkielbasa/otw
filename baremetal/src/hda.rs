//! Intel High Definition Audio: the sound of most PCs (and QEMU's
//! `intel-hda`). The controller is reset, its codecs found through the
//! command ring (CORB) and response ring (RIRB), the first codec with an
//! output path set up (`otw_vm::audio::hda`: the widgets, the path, the
//! commands), and one output stream started on a cyclic buffer of eight
//! pieces (a buffer descriptor list). A task of its own then keeps the
//! buffer filled from the system's mixer a little ahead of where the
//! controller plays (its link position), polled: no interrupts.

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
/// The stream's number (its tag on the link): any of 1–15.
const STREAM: u8 = 1;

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
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        regs.w16(hda::CORBWP, write as u16);
        loop {
            let entries = self.rirb_entries;
            if !wait_for(20_000, || regs.r16(hda::RIRBWP) as usize & 0xFF != self.rirb_read) {
                return None;
            }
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

impl Output {
    fn start(regs: Registers, at: u32, format: u16) -> Self {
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
        regs.w8(at + sd::CTL + 2, STREAM << 4);
        // Silence to start with, as far ahead as the buffer is kept.
        let output = Self { regs, at, ring, _list: list, write: AHEAD };
        regs.w8(at + sd::CTL, sd::CTL_RUN as u8);
        output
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
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.write = (self.write + need) % RING;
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
        otw_vm::audio::mixer::with(|mixer| mixer.attach_hardware("HD Audio"));
        sched::spawn(move || run(controller, output));
        return true;
    }
    false
}

/// The task: keep the buffer filled.
fn run(controller: Controller, mut output: Output) {
    let _keep = controller;
    let mut samples = Vec::with_capacity(AHEAD / 2);
    loop {
        output.fill(&mut samples);
        sched::sleep_us(2_000);
    }
}
