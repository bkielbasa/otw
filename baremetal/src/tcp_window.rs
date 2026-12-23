//! The receive window smoltcp last advertised on each TCP connection, read
//! from the frames it sends, and the incoming segments that would take its
//! received data past it, dropped before smoltcp sees them (#1755).
//!
//! smoltcp 0.12 takes a segment's data as long as its receive buffer has
//! room, not only up to the window it last advertised, and each poll it
//! works out how much of that window is still open as `last ack + last
//! window - next ack` (`window_to_update`): a subtraction of sequence
//! numbers that panics ("attempt to subtract sequence numbers with
//! underflow") once the data it holds reaches past the advertised edge.
//! Its own windows bring that about with an honest sender: a window is
//! sent in units of 2^shift bytes (8 with the 256 KiB buffer), rounded
//! down, so an ACK sent after a segment whose length is not a multiple of
//! 8 (1460 bytes is not), with nothing read in between, moves the right
//! edge back by up to 7 bytes, and the sender, allowed up to the older
//! edge, sends up to it. The kernel panicked so on a laptop at 80 % of a
//! 60 MB download.
//!
//! The rule kept here: a segment's data may reach the edge last advertised
//! only when it starts at or before the last acknowledged byte (it may
//! join out-of-order data held after it, which is itself within the rule
//! below); a segment starting later (out of order, perhaps) must end
//! 2^shift - 1 bytes short of it, so that no later, shrunk edge can be
//! passed when a hole before it is filled. Every later edge is at least
//! that far up: an edge is `next byte + window rounded down`, at least
//! `first unread byte + buffer - (2^shift - 1)`, and the first unread byte
//! only moves on. What is dropped is not lost: unacknowledged, it is sent
//! again once the window has opened (smoltcp sends a window update when
//! the program reads).
//!
//! Every frame smoltcp sends passes `sent` (the card's sending side), and
//! every frame it is given passes `admits` first.

use alloc::collections::BTreeMap;

/// A connection as this computer sees it: its address and port, then the
/// other end's (IPv4 addresses as numbers).
pub type Connection = (u32, u16, u32, u16);

const SYN: u8 = 0x02;
const RST: u8 = 0x04;
const ACK: u8 = 0x10;

/// What this side last told the other end it may send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Advertised {
    /// The last acknowledgement sent and the window's right edge with it
    /// (None before one: only a SYN went out).
    last: Option<(u32, u32)>,
    /// How far this side's window fields are shifted (RFC 7323), 0
    /// without window scaling.
    shift: u8,
    /// Our SYN went out and the other end's SYN|ACK has not come yet: the
    /// window the SYN offered, and that without a window scale option in
    /// the answer there is no scaling.
    syn_window: Option<u16>,
}

/// The windows advertised, connection by connection.
#[derive(Debug, Default)]
pub struct ReceiveWindows {
    connections: BTreeMap<Connection, Advertised>,
}

/// What a frame carries of a TCP segment.
#[derive(Debug)]
struct Segment {
    source: (u32, u16),
    destination: (u32, u16),
    seq: u32,
    ack: Option<u32>,
    window: u16,
    flags: u8,
    window_scale: Option<u8>,
    payload: usize,
}

/// `a` is past `b` in sequence space (RFC 1982).
fn after(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes([bytes[0], bytes[1]])
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// The TCP segment in an Ethernet frame, if it holds a whole one smoltcp
/// could read (IPv4, not a fragment, its lengths inside the frame).
fn segment(frame: &[u8]) -> Option<Segment> {
    if frame.get(12..14)? != [0x08, 0x00] {
        return None;
    }
    let ip = &frame[14..];
    let header = usize::from(*ip.first()? & 0x0f) * 4;
    if ip[0] >> 4 != 4 || header < 20 || ip.len() < header || ip[9] != 6 || be16(&ip[6..8]) & 0x3fff != 0 {
        return None;
    }
    let ip = ip.get(..usize::from(be16(&ip[2..4])))?;
    let tcp = ip.get(header..)?;
    let offset = usize::from(*tcp.get(12)? >> 4) * 4;
    if offset < 20 || tcp.len() < offset {
        return None;
    }
    let flags = tcp[13];
    let mut window_scale = None;
    let mut options = &tcp[20..offset];
    while let Some(&kind) = options.first() {
        match kind {
            0 => break,
            1 => options = &options[1..],
            _ => {
                let length = usize::from(*options.get(1)?);
                if length < 2 || length > options.len() {
                    return None;
                }
                if kind == 3 && length == 3 {
                    window_scale = Some(options[2]);
                }
                options = &options[length..];
            }
        }
    }
    Some(Segment {
        source: (be32(&ip[12..16]), be16(&tcp[0..2])),
        destination: (be32(&ip[16..20]), be16(&tcp[2..4])),
        seq: be32(&tcp[4..8]),
        ack: (flags & ACK != 0).then(|| be32(&tcp[8..12])),
        window: be16(&tcp[14..16]),
        flags,
        window_scale,
        payload: tcp.len() - offset,
    })
}

impl ReceiveWindows {
    pub fn new() -> Self {
        Self::default()
    }

    /// A frame smoltcp sends: the acknowledgement and window it gives on
    /// its connection, a new connection (SYN), or its end (RST).
    pub fn sent(&mut self, frame: &[u8]) {
        let Some(s) = segment(frame) else {
            return;
        };
        let key = (s.source.0, s.source.1, s.destination.0, s.destination.1);
        if s.flags & RST != 0 {
            self.connections.remove(&key);
            return;
        }
        if s.flags & SYN != 0 {
            // A SYN's window is never scaled; the scaling the connection
            // uses is its option (in a SYN|ACK, only as the answer to a
            // SYN that had one).
            let shift = s.window_scale.unwrap_or(0).min(14);
            let last = s.ack.map(|ack| (ack, ack.wrapping_add(u32::from(s.window))));
            let syn_window = s.ack.is_none().then_some(s.window);
            self.connections.insert(key, Advertised { last, shift, syn_window });
            return;
        }
        if let (Some(c), Some(ack)) = (self.connections.get_mut(&key), s.ack) {
            c.last = Some((ack, ack.wrapping_add(u32::from(s.window) << c.shift)));
        }
    }

    /// Whether a frame that came in may go on to smoltcp: anything but a
    /// segment whose data would reach past the window last advertised on
    /// its connection (see the module's rule).
    pub fn admits(&mut self, frame: &[u8]) -> bool {
        let Some(s) = segment(frame) else {
            return true;
        };
        let key = (s.destination.0, s.destination.1, s.source.0, s.source.1);
        let Some(c) = self.connections.get_mut(&key) else {
            return true;
        };
        if s.flags & RST != 0 {
            return true;
        }
        let mut start = s.seq;
        if s.flags & SYN != 0 {
            if s.ack.is_none() {
                return true;
            }
            // The answer to our SYN: scaling only if it has the option
            // too; the window open is the one our SYN offered (unscaled,
            // smaller than what smoltcp reckons from it), from its first
            // byte.
            start = s.seq.wrapping_add(1);
            if let Some(window) = c.syn_window.take() {
                if s.window_scale.is_none() {
                    c.shift = 0;
                }
                c.last = Some((start, start.wrapping_add(u32::from(window))));
            }
        }
        let Some((last_ack, edge)) = c.last else {
            return true;
        };
        if s.payload == 0 {
            return true;
        }
        let end = start.wrapping_add(s.payload as u32);
        let limit = if after(start, last_ack) { edge.wrapping_sub((1u32 << c.shift) - 1) } else { edge };
        !after(end, limit)
    }

    /// How many connections are known.
    pub fn len(&self) -> usize {
        self.connections.len()
    }

    /// Forget the connections `live` does not keep (those smoltcp no
    /// longer has).
    pub fn retain(&mut self, mut live: impl FnMut(&Connection) -> bool) {
        self.connections.retain(|key, _| live(key));
    }
}

#[cfg(test)]
mod tests {
    use super::ReceiveWindows;
    use alloc::vec::Vec;

    const HERE: (u32, u16) = (0x0a00_0002, 49152);
    const THERE: (u32, u16) = (0x5db8_d822, 443);
    const SYN: u8 = 0x02;
    const RST: u8 = 0x04;
    const ACK: u8 = 0x10;
    /// smoltcp's receive buffer in the kernel (`TCP_RECEIVE`) and the
    /// window scale it offers for it.
    const BUFFER: u32 = 256 * 1024;
    const SHIFT: u8 = 3;

    /// A TCP segment in an Ethernet frame (checksums left 0: smoltcp
    /// checks them, this does not read them).
    fn frame(from: (u32, u16), to: (u32, u16), seq: u32, ack: Option<u32>, flags: u8, window: u16, scale: Option<u8>, payload: usize) -> Vec<u8> {
        let options: Vec<u8> = scale.map(|s| alloc::vec![1, 3, 3, s]).unwrap_or_default();
        let tcp_len = 20 + options.len();
        let total = 20 + tcp_len + payload;
        let mut f = alloc::vec![0u8; 14 + total];
        f[12..14].copy_from_slice(&[0x08, 0x00]);
        let ip = &mut f[14..];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&(total as u16).to_be_bytes());
        ip[6] = 0x40;
        ip[8] = 64;
        ip[9] = 6;
        ip[12..16].copy_from_slice(&from.0.to_be_bytes());
        ip[16..20].copy_from_slice(&to.0.to_be_bytes());
        let tcp = &mut ip[20..];
        tcp[0..2].copy_from_slice(&from.1.to_be_bytes());
        tcp[2..4].copy_from_slice(&to.1.to_be_bytes());
        tcp[4..8].copy_from_slice(&seq.to_be_bytes());
        tcp[8..12].copy_from_slice(&ack.unwrap_or(0).to_be_bytes());
        tcp[12] = ((tcp_len / 4) as u8) << 4;
        tcp[13] = flags | if ack.is_some() { ACK } else { 0 };
        tcp[14..16].copy_from_slice(&window.to_be_bytes());
        tcp[20..20 + options.len()].copy_from_slice(&options);
        f
    }

    /// What this side sends: an ACK of `ack` with `window`.
    fn ack(w: &mut ReceiveWindows, ack: u32, window: u16) {
        w.sent(&frame(HERE, THERE, 1, Some(ack), 0, window, None, 0));
    }

    /// Whether data at `seq` of `len` bytes from the other end gets in.
    fn data(w: &mut ReceiveWindows, seq: u32, len: usize) -> bool {
        w.admits(&frame(THERE, HERE, seq, Some(1), 0, 65535, None, len))
    }

    /// A connection this side opened (as `connect_port` does), the other
    /// end's first byte at `first`, scaling on both sides when `scaled`.
    fn connected(first: u32, scaled: bool) -> ReceiveWindows {
        let mut w = ReceiveWindows::new();
        w.sent(&frame(HERE, THERE, 0, None, SYN, 65535, Some(SHIFT), 0));
        assert!(w.admits(&frame(THERE, HERE, first.wrapping_sub(1), Some(1), SYN, 65535, scaled.then_some(7), 0)));
        w
    }

    #[test]
    fn data_past_a_window_that_moved_back_is_dropped() {
        // The panic's case (#1755): an ACK at a multiple of 8 bytes
        // offers up to the buffer's end; 4 bytes later, nothing read, the
        // window (in units of 8) ends 4 bytes short; the sender, told the
        // older edge, sends up to it.
        let s = 1000u32;
        let mut w = connected(s, true);
        let filled = BUFFER - 1000;
        ack(&mut w, s + filled, (1000 >> SHIFT) as u16);
        assert!(data(&mut w, s + filled, 4));
        ack(&mut w, s + filled + 4, (996 >> SHIFT) as u16);
        assert!(!data(&mut w, s + filled + 4, 996), "it reaches 4 bytes past the edge smoltcp last advertised");
        assert!(data(&mut w, s + filled + 4, 992), "up to the edge it gets in");
    }

    #[test]
    fn data_starting_past_the_last_ack_stays_short_of_the_edge_by_the_rounding() {
        // Out of order: it may join the data before it only once a hole
        // is filled, by when the edge may have moved back by up to 7.
        let s = 5u32;
        let mut w = connected(s, true);
        ack(&mut w, s + 100, 100);
        let edge = s + 100 + (100 << SHIFT);
        assert!(data(&mut w, s + 100, 800), "in order, up to the edge");
        assert!(!data(&mut w, s + 200, (edge - (s + 200)) as usize), "out of order, to the edge");
        assert!(data(&mut w, s + 200, (edge - 7 - (s + 200)) as usize), "out of order, 7 short");
    }

    #[test]
    fn without_scaling_on_the_other_side_windows_count_in_bytes() {
        let s = 77u32;
        let mut w = connected(s, false);
        ack(&mut w, s, 1000);
        assert!(data(&mut w, s, 1000));
        assert!(!data(&mut w, s, 1001));
        assert!(data(&mut w, s + 1, 999), "no rounding: out of order may reach the edge");
    }

    #[test]
    fn before_this_side_acks_the_window_is_the_one_its_syn_offered() {
        let s = 9u32;
        let mut w = connected(s, true);
        assert!(data(&mut w, s, 1000));
        // Out of order (past the last ACK): 7 short of the SYN's 65535,
        // which is not scaled.
        assert!(data(&mut w, s + 60_000, 5_528));
        assert!(!data(&mut w, s + 60_000, 5_529));
    }

    #[test]
    fn a_connection_from_the_other_end_takes_the_window_of_this_sides_syn_ack() {
        let mut w = ReceiveWindows::new();
        assert!(w.admits(&frame(THERE, HERE, 499, None, SYN, 65535, Some(7), 0)), "SYNs always get in");
        w.sent(&frame(HERE, THERE, 0, Some(500), SYN, 65535, Some(SHIFT), 0));
        assert!(data(&mut w, 500, 1000));
        assert!(data(&mut w, 500 + 60_000, 5_528));
        assert!(!data(&mut w, 500 + 60_000, 5_529), "a SYN|ACK's window is not scaled");
        ack(&mut w, 500, 10_000);
        assert!(data(&mut w, 500 + 70_000, 9_993), "then it is");
        assert!(!data(&mut w, 500 + 70_000, 9_994));
    }

    #[test]
    fn sequence_numbers_wrap() {
        let s = u32::MAX - 10;
        let mut w = connected(s, true);
        ack(&mut w, s, 4);
        assert!(data(&mut w, s, 32));
        assert!(!data(&mut w, s, 33));
        assert!(data(&mut w, s.wrapping_sub(100), 50), "a retransmission of old data");
    }

    #[test]
    fn a_probe_of_a_closed_window_is_dropped() {
        // Fewer than 8 bytes free: the window sent is 0, the buffer still
        // has room smoltcp would fill.
        let s = 3u32;
        let mut w = connected(s, true);
        ack(&mut w, s + BUFFER - 5, 0);
        assert!(!data(&mut w, s + BUFFER - 5, 1));
        assert!(w.admits(&frame(THERE, HERE, s + BUFFER - 5, Some(1), 0x01, 0, None, 0)), "a FIN takes no room");
    }

    #[test]
    fn other_frames_and_connections_pass() {
        let mut w = connected(1, true);
        ack(&mut w, 1, 0);
        assert!(!data(&mut w, 1, 1));
        let other = (THERE.0, 80);
        assert!(w.admits(&frame(other, HERE, 1, Some(1), 0, 0, None, 1000)), "another connection");
        let mut arp = frame(THERE, HERE, 1, Some(1), 0, 0, None, 1000);
        arp[12..14].copy_from_slice(&[0x08, 0x06]);
        assert!(w.admits(&arp));
        let mut fragment = frame(THERE, HERE, 1, Some(1), 0, 0, None, 1000);
        fragment[14 + 6] = 0x20;
        assert!(w.admits(&fragment), "smoltcp drops fragments itself");
        assert!(w.admits(&[0u8; 20]));
        let mut short = frame(THERE, HERE, 1, Some(1), 0, 0, None, 1000);
        short.truncate(60);
        assert!(w.admits(&short), "smoltcp drops it itself");
    }

    #[test]
    fn a_reset_or_a_new_syn_ends_what_was_known() {
        let mut w = connected(1, true);
        ack(&mut w, 1, 0);
        w.sent(&frame(HERE, THERE, 1, Some(1), RST, 0, None, 0));
        assert_eq!(w.len(), 0);
        assert!(data(&mut w, 1, 1000));
        let mut w = connected(1, true);
        ack(&mut w, 1, 0);
        w.sent(&frame(HERE, THERE, 0, None, SYN, 65535, Some(SHIFT), 0));
        assert!(data(&mut w, 1, 1000), "a new connection on the same ports, no ACK sent yet");
    }

    #[test]
    fn retain_forgets_connections_that_are_gone() {
        let mut w = connected(1, true);
        w.sent(&frame(HERE, (THERE.0, 80), 0, None, SYN, 65535, Some(SHIFT), 0));
        assert_eq!(w.len(), 2);
        w.retain(|c| c.3 == 80);
        assert_eq!(w.len(), 1);
    }

    /// smoltcp 0.12's receiving side of one connection, as far as the
    /// panic goes (socket/tcp.rs): it takes data from its next byte to its
    /// buffer's end (out of order too), ACKs `next byte` with
    /// `free >> shift`, and panics in `window_to_update` when the next
    /// byte is past the last edge it advertised. Offsets from the first
    /// data byte; `first` is its sequence number.
    struct Smoltcp {
        first: u32,
        /// The first byte not read, and how many after it are in order.
        unread: u64,
        held: u64,
        /// Out-of-order ranges kept (start, end).
        later: Vec<(u64, u64)>,
        /// The last ACK's byte and edge.
        last_ack: u64,
        last_edge: u64,
        delivered: u64,
    }

    impl Smoltcp {
        fn new(first: u32) -> Self {
            Smoltcp { first, unread: 0, held: 0, later: Vec::new(), last_ack: 0, last_edge: u64::from(65535u16), delivered: 0 }
        }

        fn next(&self) -> u64 {
            self.unread + self.held
        }

        /// A segment of [start, end): Err when smoltcp would panic.
        fn take(&mut self, start: u64, end: u64) -> Result<(), ()> {
            let (from, to) = (start.max(self.next()), end.min(self.unread + u64::from(BUFFER)));
            if from < to {
                self.later.push((from, to));
                self.later.sort();
                let mut rest = Vec::new();
                for &(a, b) in &self.later {
                    if a <= self.next() {
                        self.held = self.held.max(b - self.unread);
                    } else {
                        rest.push((a, b));
                    }
                }
                rest.retain(|&(_, b)| b > self.next());
                self.later = rest;
            }
            if self.next() > self.last_edge {
                return Err(());
            }
            Ok(())
        }

        fn ack(&mut self, w: Option<&mut ReceiveWindows>) -> (u64, u64) {
            let window = ((u64::from(BUFFER) - self.held) >> SHIFT).min(65535);
            self.last_ack = self.next();
            self.last_edge = self.next() + (window << SHIFT);
            if let Some(w) = w {
                ack(w, self.first.wrapping_add(self.last_ack as u32), window as u16);
            }
            (self.last_ack, self.last_edge)
        }

        fn read(&mut self, n: u64) {
            let n = n.min(self.held);
            self.unread += n;
            self.held -= n;
            self.delivered += n;
        }
    }

    /// A small deterministic random source.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    /// A transfer of `total` bytes from a sender that uses the furthest
    /// edge it was ever told (allowed: a receiver must not shrink its
    /// window), loses segments now and then, and goes back to its last
    /// ACK when stuck, to a program that reads at random moments. Err
    /// with the offset at which smoltcp would have panicked.
    fn transfer(seed: u64, total: u64, guarded: bool) -> Result<(), u64> {
        let mut rng = Rng(seed);
        let first = (seed as u32).wrapping_mul(2654435761);
        let mut w = connected(first, true);
        let mut rx = Smoltcp::new(first);
        let (mut acked, mut furthest) = rx.ack(Some(&mut w));
        let mut sent = 0u64;
        let mut idle = 0;
        while rx.delivered < total {
            for _ in 0..rng.below(12) {
                let size = (1 + rng.below(1460)).min(furthest.saturating_sub(sent)).min(total - sent);
                if size == 0 {
                    break;
                }
                let lost = rng.below(40) == 0;
                let seq = first.wrapping_add(sent as u32);
                if !lost && (!guarded || data(&mut w, seq, size as usize)) {
                    rx.take(sent, sent + size).map_err(|_| sent + size)?;
                }
                sent += size;
            }
            if rng.below(2) == 0 {
                let (a, e) = rx.ack(Some(&mut w));
                if a > acked {
                    idle = 0;
                }
                acked = acked.max(a);
                furthest = furthest.max(e);
            }
            // On average a little slower than the network: the window
            // fills, and the sender works at its edge.
            if rng.below(6) == 0 {
                let n = rng.below(40_000);
                rx.read(n);
            }
            idle += 1;
            if idle > 6 {
                sent = acked;
                idle = 0;
            }
        }
        Ok(())
    }

    #[test]
    fn without_the_check_smoltcps_window_arithmetic_is_passed() {
        // The model of smoltcp's receiver is the one that panicked: an
        // honest sender gets it past its own edge (in runs 4 and 8 of
        // these; real smoltcp 0.12.0 panicked in 2 of 4 such runs).
        let failed: Vec<u64> = (1..=8).filter(|&seed| transfer(seed, 8 << 20, false).is_err()).collect();
        assert_eq!(failed, [4, 8]);
    }

    #[test]
    fn a_long_transfer_with_losses_and_reads_at_any_moment_stays_inside() {
        for seed in 1..=8 {
            assert_eq!(transfer(seed, 8 << 20, true), Ok(()), "seed {seed}");
        }
    }
}
