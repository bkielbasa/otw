//! PS/2 mouse packets: 3 bytes (buttons, X, Y), or 4 with an IntelliMouse
//! wheel (`crate::io::ps2_init` turns it on when the mouse has one). Pure,
//! tested on the host (tests/baremetal_input.rs).

/// A whole packet, as the desktop takes it: a move in screen directions
/// (y grows downwards), the wheel (notches, positive away from the user),
/// the buttons (bit 0 left, 1 right, 2 middle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub dx: i32,
    pub dy: i32,
    pub wheel: i32,
    pub buttons: u8,
}

/// Bytes from the mouse, put together into packets.
#[derive(Clone, Copy, Debug)]
pub struct Packets {
    bytes: [u8; 4],
    have: usize,
    length: usize,
}

impl Packets {
    pub const fn new(wheel: bool) -> Self {
        Self { bytes: [0; 4], have: 0, length: if wheel { 4 } else { 3 } }
    }

    /// The next byte; a report when it ends a packet.
    pub fn push(&mut self, byte: u8) -> Option<Report> {
        // The first byte always has bit 3 set: anything else is the middle
        // of a packet whose start was lost.
        if self.have == 0 && byte & 0x08 == 0 {
            return None;
        }
        self.bytes[self.have] = byte;
        self.have += 1;
        if self.have < self.length {
            return None;
        }
        self.have = 0;
        let [flags, dx, dy, z] = self.bytes;
        let dx = dx as i32 - if flags & 0x10 != 0 { 256 } else { 0 };
        let dy = dy as i32 - if flags & 0x20 != 0 { 256 } else { 0 };
        // The wheel's 4 bits (signed): positive towards the user.
        let wheel = if self.length == 4 { -(((z << 4) as i8) >> 4) as i32 } else { 0 };
        Some(Report { dx, dy: -dy, wheel, buttons: flags & 7 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(packets: &mut Packets, bytes: &[u8]) -> Option<Report> {
        let mut last = None;
        for &b in bytes {
            last = packets.push(b);
        }
        last
    }

    #[test]
    fn three_byte_packets() {
        let mut packets = Packets::new(false);
        // Right a bit, up a bit (PS/2's Y grows upwards), left button.
        assert_eq!(packets.push(0x09), None);
        assert_eq!(packets.push(5), None);
        assert_eq!(packets.push(3), Some(Report { dx: 5, dy: -3, wheel: 0, buttons: 1 }));
        // Negative moves: the sign bits in the first byte.
        assert_eq!(feed(&mut packets, &[0x38, 0xFE, 0xFC]), Some(Report { dx: -2, dy: 4, wheel: 0, buttons: 0 }));
        // Middle button.
        assert_eq!(feed(&mut packets, &[0x0C, 0, 0]), Some(Report { dx: 0, dy: 0, wheel: 0, buttons: 4 }));
    }

    #[test]
    fn a_lost_start_is_skipped() {
        let mut packets = Packets::new(false);
        assert_eq!(packets.push(0x05), None, "bit 3 clear: not a first byte");
        assert_eq!(feed(&mut packets, &[0x08, 1, 1]), Some(Report { dx: 1, dy: -1, wheel: 0, buttons: 0 }));
    }

    #[test]
    fn intellimouse_wheel() {
        let mut packets = Packets::new(true);
        assert_eq!(feed(&mut packets, &[0x08, 0, 0]), None, "4 bytes a packet");
        assert_eq!(packets.push(0x0F), Some(Report { dx: 0, dy: 0, wheel: 1, buttons: 0 }), "Z = -1: a notch away");
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x01]), Some(Report { dx: 0, dy: 0, wheel: -1, buttons: 0 }));
        // The 5-button mouse's upper bits (buttons 4 and 5) are not the wheel.
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x32]), Some(Report { dx: 0, dy: 0, wheel: -2, buttons: 0 }));
    }

    #[test]
    fn wheel_packets_after_a_middle_click() {
        let mut packets = Packets::new(true);
        // A notch first, then the middle button down and up (each a whole
        // 4-byte packet), then notches both ways.
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x0F]), Some(Report { dx: 0, dy: 0, wheel: 1, buttons: 0 }));
        assert_eq!(feed(&mut packets, &[0x0C, 0, 0, 0x00]), Some(Report { dx: 0, dy: 0, wheel: 0, buttons: 4 }));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x00]), Some(Report { dx: 0, dy: 0, wheel: 0, buttons: 0 }));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x0F]), Some(Report { dx: 0, dy: 0, wheel: 1, buttons: 0 }));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x01]), Some(Report { dx: 0, dy: 0, wheel: -1, buttons: 0 }));
        // The same with the pointer moving (Y sign bit) and a notch in the
        // button's own packets.
        assert_eq!(feed(&mut packets, &[0x2C, 1, 0xFF, 0x01]), Some(Report { dx: 1, dy: 1, wheel: -1, buttons: 4 }));
        assert_eq!(feed(&mut packets, &[0x08, 0, 0, 0x0F]), Some(Report { dx: 0, dy: 0, wheel: 1, buttons: 0 }));
    }
}
