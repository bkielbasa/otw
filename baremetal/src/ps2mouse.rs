//! PS/2 mouse packets: 3 bytes (buttons, X, Y), or 4 with an IntelliMouse
//! wheel (`crate::io::ps2_init` turns it on when the mouse has one). Pure,
//! tested on the host (tests/baremetal_input.rs).

/// A whole packet, as the desktop takes it: a move in screen directions
/// (y grows downwards), the wheel (notches, positive away from the user),
/// the horizontal wheel (`pan`, to the right), the buttons (bit 0 left,
/// 1 right, 2 middle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub dx: i32,
    pub dy: i32,
    pub wheel: i32,
    pub pan: i32,
    pub buttons: u8,
}

/// Bytes from the mouse, put together into packets.
#[derive(Clone, Copy, Debug)]
pub struct Packets {
    bytes: [u8; 4],
    have: usize,
    id: u8,
    /// When the last byte came (microseconds).
    last_at: u64,
    /// Out of step: the next packet starts with the first byte after a
    /// pause.
    resync: bool,
}

/// A packet's bytes come within a few milliseconds of each other: a part
/// of one left waiting longer lost the rest.
const TIMEOUT_US: u64 = 30_000;
/// Packets come apart (a mouse sends at most 100 a second here; QEMU sends
/// what each move or click makes at once): out of step, a byte after a
/// pause this long starts one.
const PAUSE_US: u64 = 3_000;

/// Which of the mouse's bytes the desktop is woken for (#2272): the one
/// that ends a packet, not each of its three or four, which come about a
/// millisecond apart. Counted by the interrupt handler, apart from
/// [`Packets`]. In doubt a byte wakes it; one wrongly passed over is found
/// at the next timer tick.
#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))] // (No PS/2 there.)
#[derive(Debug, Default)]
pub struct PacketEnds {
    have: core::sync::atomic::AtomicU8,
    last_at: core::sync::atomic::AtomicU64,
}

#[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
impl PacketEnds {
    pub const fn new() -> Self {
        Self { have: core::sync::atomic::AtomicU8::new(0), last_at: core::sync::atomic::AtomicU64::new(0) }
    }

    /// The next byte, at `at_us`, of the mouse that answered `id`: whether
    /// the desktop is to look. (Only the interrupt handler calls it, on
    /// one CPU.)
    pub fn ends(&self, id: u8, byte: u8, at_us: u64) -> bool {
        use core::sync::atomic::Ordering::Relaxed;
        let pause = at_us.saturating_sub(self.last_at.swap(at_us, Relaxed));
        let have = if pause >= PAUSE_US { 0 } else { self.have.load(Relaxed) };
        // (Not a packet's first byte: out of step.)
        if have == 0 && byte & 0x08 == 0 {
            self.have.store(0, Relaxed);
            return true;
        }
        let whole = have + 1 >= if id == 0 { 3 } else { 4 };
        self.have.store(if whole { 0 } else { have + 1 }, Relaxed);
        whole
    }
}

impl Packets {
    /// For the mouse that answered `id`: 0 a plain mouse, 3 an IntelliMouse
    /// (a wheel), 4 an IntelliMouse Explorer (a wheel and 5 buttons).
    pub const fn new(id: u8) -> Self {
        Self { bytes: [0; 4], have: 0, id, last_at: 0, resync: false }
    }

    /// The last whole packet's bytes.
    pub fn packet(&self) -> &[u8] {
        &self.bytes[..if self.id == 0 { 3 } else { 4 }]
    }

    /// Bytes were lost before the next one (the desktop's queue was full),
    /// the last at `at_us`: where packets start is not known until the next
    /// pause.
    pub fn lost(&mut self, at_us: u64) {
        self.have = 0;
        self.resync = true;
        self.last_at = at_us;
    }

    /// The next byte, which came at `at_us` (microseconds); a report when it
    /// ends a packet.
    pub fn push(&mut self, byte: u8, at_us: u64) -> Option<Report> {
        let pause = at_us.saturating_sub(self.last_at);
        self.last_at = at_us;
        if self.have > 0 && pause >= TIMEOUT_US {
            self.have = 0;
        }
        if self.have == 0 {
            // The first byte always has bit 3 set: anything else is the
            // middle of a packet whose start was lost, and the rest of that
            // packet may have bit 3 set too (a notch's Z, a small move left).
            if byte & 0x08 == 0 || (self.resync && pause < PAUSE_US) {
                self.resync = true;
                return None;
            }
            self.resync = false;
        }
        self.bytes[self.have] = byte;
        self.have += 1;
        if self.have < if self.id == 0 { 3 } else { 4 } {
            return None;
        }
        self.have = 0;
        let [flags, dx, dy, z] = self.bytes;
        let dx = dx as i32 - if flags & 0x10 != 0 { 256 } else { 0 };
        let dy = dy as i32 - if flags & 0x20 != 0 { 256 } else { 0 };
        let (wheel, pan) = match self.id {
            0 => (0, 0),
            // Z: a signed byte, positive towards the user.
            3 => (-(z as i8 as i32), 0),
            // Buttons 4 and 5 above a 4-bit Z, or a 6-bit wheel marked by
            // the top bits (as Linux reads them).
            _ => {
                let six = ((z << 2) as i8 >> 2) as i32;
                match z & 0xC0 {
                    0x40 => (0, six),
                    0x80 => (six, 0),
                    _ => (-(((z << 4) as i8 >> 4) as i32), 0),
                }
            }
        };
        Some(Report { dx, dy: -dy, wheel, pan, buttons: flags & 7 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1000;

    /// `bytes` all come at `at`; the last byte's report.
    fn feed(packets: &mut Packets, bytes: &[u8], at: u64) -> Option<Report> {
        let mut last = None;
        for &b in bytes {
            last = packets.push(b, at);
        }
        last
    }

    /// Every report from bursts of bytes, each burst at its time.
    fn reports(packets: &mut Packets, bursts: &[(u64, &[u8])]) -> Vec<Report> {
        bursts.iter().flat_map(|&(at, bytes)| bytes.iter().filter_map(|&b| packets.push(b, at)).collect::<Vec<_>>()).collect()
    }

    fn report(dx: i32, dy: i32, wheel: i32, buttons: u8) -> Report {
        Report { dx, dy, wheel, pan: 0, buttons }
    }

    #[test]
    fn three_byte_packets() {
        let mut packets = Packets::new(0);
        // Right a bit, up a bit (PS/2's Y grows upwards), left button.
        assert_eq!(packets.push(0x09, 0), None);
        assert_eq!(packets.push(5, 0), None);
        assert_eq!(packets.push(3, 0), Some(report(5, -3, 0, 1)));
        // Negative moves: the sign bits in the first byte.
        assert_eq!(feed(&mut packets, &[0x38, 0xFE, 0xFC], 10 * MS), Some(report(-2, 4, 0, 0)));
        // Middle button.
        assert_eq!(feed(&mut packets, &[0x0C, 0, 0], 20 * MS), Some(report(0, 0, 0, 4)));
    }

    #[test]
    fn a_lost_start_is_skipped() {
        let mut packets = Packets::new(0);
        assert_eq!(packets.push(0x05, 0), None, "bit 3 clear: not a first byte");
        assert_eq!(feed(&mut packets, &[0x08, 1, 1], 10 * MS), Some(report(1, -1, 0, 0)));
    }

    #[test]
    fn intellimouse_wheel() {
        let mut packets = Packets::new(3);
        assert_eq!(feed(&mut packets, &[0x08, 0, 0], 0), None, "4 bytes a packet");
        assert_eq!(packets.push(0xFF, 0), Some(report(0, 0, 1, 0)), "Z = -1: a notch away");
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x01], 10 * MS), Some(report(0, 0, -1, 0)));
    }

    #[test]
    fn an_intellimouse_wheel_is_a_whole_signed_byte() {
        // Mouse 3's Z is a signed byte: a quick spin's 8 notches or more
        // are neither turned around nor lost.
        let mut packets = Packets::new(3);
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x08], 0), Some(report(0, 0, -8, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xF0], 10 * MS), Some(report(0, 0, 16, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x81], 20 * MS), Some(report(0, 0, 127, 0)));
    }

    #[test]
    fn an_explorer_mouse_has_buttons_4_and_5_above_its_wheel() {
        // Mouse 4: Z in the low 4 bits, buttons 4 and 5 in bits 4 and 5
        // (not the wheel); 0x40 marks the horizontal wheel, 0x80 a 6-bit
        // vertical one (as Linux reads them).
        let mut packets = Packets::new(4);
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x32], 0), Some(report(0, 0, -2, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x0F], 10 * MS), Some(report(0, 0, 1, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x41], 20 * MS), Some(Report { pan: 1, ..report(0, 0, 0, 0) }));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x7F], 30 * MS), Some(Report { pan: -1, ..report(0, 0, 0, 0) }));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xBF], 40 * MS), Some(report(0, 0, -1, 0)));
    }

    #[test]
    fn wheel_packets_after_a_middle_click() {
        let mut packets = Packets::new(3);
        // A notch first, then the middle button down and up (each a whole
        // 4-byte packet), then notches both ways.
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xFF], 0), Some(report(0, 0, 1, 0)));
        assert_eq!(feed(&mut packets, &[0x0C, 0, 0, 0x00], 10 * MS), Some(report(0, 0, 0, 4)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x00], 20 * MS), Some(report(0, 0, 0, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xFF], 30 * MS), Some(report(0, 0, 1, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x01], 40 * MS), Some(report(0, 0, -1, 0)));
        // The same with the pointer moving (Y sign bit) and a notch in the
        // button's own packets.
        assert_eq!(feed(&mut packets, &[0x2C, 1, 0xFF, 0x01], 50 * MS), Some(report(1, 1, -1, 4)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xFF], 60 * MS), Some(report(0, 0, 1, 0)));
    }

    #[test]
    fn quick_notches_around_a_middle_click_as_qemu_sent_them() {
        // #53, the bytes QEMU's PS/2 mouse sent with Firefox open: five
        // notches up 10 ms apart, a middle click on a link, then twenty
        // notches down 10 ms apart (one packet a notch: the wheel
        // "button" coming up again sends none). Every notch and the click
        // come out, in order.
        let mut packets = Packets::new(3);
        let mut bursts: Vec<(u64, &[u8])> = Vec::new();
        let mut at = 0;
        for _ in 0..5 {
            bursts.push((at, &[0x08, 0, 0, 0xFF]));
            at += 10 * MS;
        }
        bursts.push((at + 50 * MS, &[0x0C, 0, 0, 0]));
        bursts.push((at + 100 * MS, &[0x08, 0, 0, 0]));
        at += 100 * MS;
        for _ in 0..20 {
            at += 10 * MS;
            bursts.push((at, &[0x08, 0, 0, 0x01]));
        }
        let got = reports(&mut packets, &bursts);
        let up = [report(0, 0, 1, 0); 5];
        let click = [report(0, 0, 0, 4), report(0, 0, 0, 0)];
        let down = [report(0, 0, -1, 0); 20];
        assert_eq!(got, [&up[..], &click, &down].concat());
    }

    #[test]
    fn bytes_lost_after_a_middle_click_make_no_click() {
        // QEMU sends a notch as two packets at once (the wheel "button"
        // down, then up). The desktop stalled after the middle click (the
        // program opening a tab): its queue filled and the start of the
        // next notch was lost. The rest of it, FF 08 00 00, read as a
        // packet would press all three buttons and throw the pointer
        // across the screen, away from the window being scrolled.
        let mut packets = Packets::new(3);
        let mut got = reports(&mut packets, &[(0, &[0x08, 0, 0, 0xFF, 0x08, 0, 0, 0]), (10 * MS, &[0x0C, 0, 0, 0]), (20 * MS, &[0x08, 0, 0, 0])]);
        packets.lost(30 * MS);
        got.extend(reports(&mut packets, &[(30 * MS, &[0xFF, 0x08, 0, 0, 0]), (50 * MS, &[0x08, 0, 0, 0xFF, 0x08, 0, 0, 0])]));
        let notch = [report(0, 0, 1, 0), report(0, 0, 0, 0)];
        let click = [report(0, 0, 0, 4), report(0, 0, 0, 0)];
        assert_eq!(got, [&notch[..], &click, &notch].concat());
    }

    /// How many of the bytes (each when it came) wake the desktop.
    fn wakes(ends: &PacketEnds, id: u8, bytes: &[(u64, u8)]) -> usize {
        bytes.iter().filter(|&&(at, byte)| ends.ends(id, byte, at)).count()
    }

    #[test]
    fn the_desktop_is_woken_once_a_packet_not_once_a_byte() {
        for (id, len) in [(0u8, 3u64), (3, 4), (4, 4)] {
            // 100 packets, 10 ms apart, a byte every 1.1 ms.
            let ends = PacketEnds::new();
            let mut bytes = Vec::new();
            for packet in 0..100u64 {
                for (n, byte) in [0x08, 2, 0xFE, 0].into_iter().enumerate().take(len as usize) {
                    bytes.push((packet * 10 * MS + n as u64 * 1100 + 5 * MS, byte));
                }
            }
            assert_eq!(wakes(&ends, id, &bytes), 100, "mouse {id}");
            // And the byte that wakes is the last: the packet is whole.
            assert!(!ends.ends(id, 0x08, 2000 * MS));
        }
    }

    #[test]
    fn in_doubt_a_mouse_byte_wakes_the_desktop() {
        let ends = PacketEnds::new();
        // No packet's first byte: the middle of one whose start was lost.
        assert!(ends.ends(3, 0x00, 10 * MS));
        assert!(ends.ends(3, 0xF0, 11 * MS));
        // A packet cut short; after the pause the next is whole again.
        assert_eq!(wakes(&ends, 3, &[(20 * MS, 0x08), (21 * MS, 1)]), 0);
        assert_eq!(wakes(&ends, 3, &[(30 * MS, 0x08), (31 * MS, 1), (32 * MS, 1)]), 0);
        assert!(ends.ends(3, 0, 33 * MS));
    }

    #[test]
    fn a_packet_well_after_the_loss_is_kept() {
        // The queue was full while the desktop stalled and took bytes again
        // after the mouse went quiet: the first byte it kept starts a
        // packet (a pause since the last one lost), half of one before it
        // does not finish.
        let mut packets = Packets::new(3);
        assert_eq!(feed(&mut packets, &[0x08, 0], 0), None);
        packets.lost(10 * MS);
        assert_eq!(feed(&mut packets, &[0x0C, 0, 0, 0], 2000 * MS), Some(report(0, 0, 0, 4)));
    }

    #[test]
    fn a_packet_left_waiting_is_thrown_away() {
        // The rest of a packet never came: what comes after a pause starts
        // a new one.
        let mut packets = Packets::new(3);
        assert_eq!(feed(&mut packets, &[0x08, 0], 0), None);
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xFF], 100 * MS), Some(report(0, 0, 1, 0)));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x01], 110 * MS), Some(report(0, 0, -1, 0)));
    }

    #[test]
    fn out_of_step_the_next_packet_starts_after_a_pause() {
        // A byte that cannot start a packet: the rest of its packet (here
        // a notch's FF) is not taken for a start either; the next packet
        // (after a pause) is.
        let mut packets = Packets::new(3);
        assert_eq!(feed(&mut packets, &[0x00, 0xFF, 0x08, 0x00, 0x00], 0), None);
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0xFF], 10 * MS), Some(report(0, 0, 1, 0)));
    }

    #[test]
    fn a_press_that_comes_with_a_move_is_where_the_move_ends() {
        // #165, the bytes QEMU sent: a move of (1000, 554) in one event
        // fills its 16-byte queue with four packets (127, 127 each); the
        // rest waits for the next event, the press, and comes with it. The
        // press is where that packet's move ends, (635, 554), as Windows
        // and Linux take it: the move and the buttons are one report.
        let mut packets = Packets::new(3);
        let mut at = (0, 0);
        for step in 0..4 {
            let r = feed(&mut packets, &[0x28, 0x7F, 0x81, 0x00], step * MS).unwrap();
            at = (at.0 + r.dx, at.1 + r.dy);
            assert_eq!(r.buttons, 0);
        }
        assert_eq!(at, (508, 508));
        let press = feed(&mut packets, &[0x29, 0x7F, 0xD2, 0x00], 1000 * MS).unwrap();
        assert_eq!(press, report(127, 46, 0, 1));
        assert_eq!((at.0 + press.dx, at.1 + press.dy), (635, 554));
    }
}
