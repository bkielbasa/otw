//! WebSockets (RFC 6455) over a connection an HTTP request upgraded
//! (#640): the handshake's key and the answer it expects, frames made
//! (a client's, masked) and read (a server's), and a connection that two
//! threads use at once, one receiving and one sending, as WinHTTP's
//! programs do (a receive is left waiting for the server while messages
//! are sent).
//!
//! The receiving side holds the connection only while it reads a little
//! (a short wait at a time, `POLL`), so a send gets in between; a close
//! frame the receiving side reads is kept for a close waiting for it, and
//! the other way round.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{errors, Wire};

/// The handshake's GUID (RFC 6455, 1.3).
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// How long the receiving side holds the connection at a time.
pub const POLL: Duration = Duration::from_millis(50);
/// How long it leaves the connection to the sending side between them.
const GAP: Duration = Duration::from_millis(2);
/// The largest frame taken from a server.
const FRAME_LIMIT: u64 = 64 << 20;

/// Opcodes.
pub const CONTINUATION: u8 = 0;
pub const TEXT: u8 = 1;
pub const BINARY: u8 = 2;
pub const CLOSE: u8 = 8;
pub const PING: u8 = 9;
pub const PONG: u8 = 10;

/// The close status of a close frame with none (1005), and a normal
/// close's (1000).
pub const NO_STATUS: u16 = 1005;
pub const NORMAL: u16 = 1000;

/// A new Sec-WebSocket-Key: 16 random bytes in base64.
pub fn new_key() -> String {
    let mut bytes = [0u8; 16];
    crate::win32::nt::fill_random(&mut bytes, 0x5753);
    crate::win32::hash::base64(&bytes)
}

/// The Sec-WebSocket-Accept a server answers `key` with.
pub fn accept_for(key: &str) -> String {
    crate::win32::hash::base64(&crate::win32::hash::sha1(format!("{}{GUID}", key.trim()).as_bytes()))
}

/// A frame: its FIN bit, opcode and payload (unmasked).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// A frame's bytes, masked with `mask` when there is one (a client's
/// frames are, a server's are not).
pub fn encode(fin: bool, opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(if fin { 0x80 } else { 0 } | (opcode & 0x0F));
    let masked = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(masked | n as u8),
        n if n <= 0xFFFF => {
            out.push(masked | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(masked | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    match mask {
        Some(mask) => {
            out.extend_from_slice(&mask);
            out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        }
        None => out.extend_from_slice(payload),
    }
    out
}

/// The first frame in `bytes` and how many bytes it took, None when it is
/// not all there yet; Err for a frame no endpoint may send (a control
/// frame fragmented or longer than 125 bytes, a reserved bit, an unknown
/// opcode, one too large).
pub fn decode(bytes: &[u8]) -> Result<Option<(Frame, usize)>, ()> {
    if bytes.len() < 2 {
        return Ok(None);
    }
    let (first, second) = (bytes[0], bytes[1]);
    let fin = first & 0x80 != 0;
    let opcode = first & 0x0F;
    if first & 0x70 != 0 || !matches!(opcode, CONTINUATION | TEXT | BINARY | CLOSE | PING | PONG) {
        return Err(());
    }
    let mut at = 2usize;
    let length = match second & 0x7F {
        126 => {
            let Some(b) = bytes.get(2..4) else { return Ok(None) };
            at = 4;
            u64::from(u16::from_be_bytes([b[0], b[1]]))
        }
        127 => {
            let Some(b) = bytes.get(2..10) else { return Ok(None) };
            at = 10;
            u64::from_be_bytes(b.try_into().map_err(|_| ())?)
        }
        n => u64::from(n),
    };
    if opcode >= CLOSE && (!fin || length > 125) {
        return Err(());
    }
    if length > FRAME_LIMIT {
        return Err(());
    }
    let mask = if second & 0x80 != 0 {
        let Some(m) = bytes.get(at..at + 4) else { return Ok(None) };
        at += 4;
        Some([m[0], m[1], m[2], m[3]])
    } else {
        None
    };
    let end = at + length as usize;
    if bytes.len() < end {
        return Ok(None);
    }
    let mut payload = bytes[at..end].to_vec();
    if let Some(mask) = mask {
        payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= mask[i % 4]);
    }
    Ok(Some((Frame { fin, opcode, payload }, end)))
}

/// A close frame's payload: the status (none for NO_STATUS) and reason.
pub fn close_payload(status: u16, reason: &[u8]) -> Vec<u8> {
    if status == NO_STATUS {
        return Vec::new();
    }
    let mut out = status.to_be_bytes().to_vec();
    out.extend_from_slice(&reason[..reason.len().min(123)]);
    out
}

/// A close frame's status and reason (NO_STATUS for an empty one).
pub fn parse_close(payload: &[u8]) -> (u16, Vec<u8>) {
    match payload {
        [a, b, reason @ ..] => (u16::from_be_bytes([*a, *b]), reason.to_vec()),
        _ => (NO_STATUS, Vec::new()),
    }
}

/// What a receive gives: part of a message (`last`: the message's end),
/// or the server's close.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Received {
    Data { binary: bool, bytes: Vec<u8>, last: bool },
    Close,
}

/// The connection's state, shared by the receiving and the sending side.
struct State {
    wire: Box<dyn Wire>,
    /// Bytes received and not yet taken as frames.
    incoming: Vec<u8>,
    /// The rest of the data frame being given out, whether it ends its
    /// message, and whether the message is binary.
    current: VecDeque<u8>,
    current_fin: bool,
    binary: bool,
    /// Whether a data frame was started and the program has not had all of it.
    delivering: bool,
    /// The server's close (status, reason), once it came.
    close_received: Option<(u16, Vec<u8>)>,
    /// Whether ours went.
    close_sent: bool,
    /// The connection failed or ended: what every later call gets.
    broken: Option<u32>,
}

/// A WebSocket connection (cheap to clone: the clones share it).
#[derive(Clone)]
pub struct Connection {
    state: Arc<Mutex<State>>,
    /// The program closed its handle: waits end.
    cancelled: Arc<AtomicBool>,
}

/// A masking key (RFC 6455 wants it unpredictable).
fn mask() -> [u8; 4] {
    let mut mask = [0u8; 4];
    crate::win32::nt::fill_random(&mut mask, 0x6d61);
    mask
}

impl Connection {
    /// Over `wire`, with `rest`, the bytes read with the 101's head.
    pub fn new(wire: Box<dyn Wire>, rest: Vec<u8>) -> Self {
        let state = State {
            wire,
            incoming: rest,
            current: VecDeque::new(),
            current_fin: false,
            binary: false,
            delivering: false,
            close_received: None,
            close_sent: false,
            broken: None,
        };
        Self { state: Arc::new(Mutex::new(state)), cancelled: Arc::new(AtomicBool::new(false)) }
    }

    fn lock(&self) -> crate::platform::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// End every wait (the program closed its handle).
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// The server's close, once it came.
    pub fn close_status(&self) -> Option<(u16, Vec<u8>)> {
        self.lock().close_received.clone()
    }

    /// Whether our close went.
    pub fn close_sent(&self) -> bool {
        self.lock().close_sent
    }

    /// Send a frame.
    pub fn send_frame(&self, fin: bool, opcode: u8, payload: &[u8]) -> Result<(), u32> {
        let mut state = self.lock();
        if let Some(code) = state.broken {
            return Err(code);
        }
        if state.close_sent {
            return Err(errors::INCORRECT_HANDLE_STATE);
        }
        let bytes = encode(fin, opcode, payload, Some(mask()));
        let result = state.wire.send(&bytes);
        if opcode == CLOSE && result.is_ok() {
            state.close_sent = true;
        }
        if let Err(code) = result {
            state.broken = Some(code);
        }
        result
    }

    /// Read until a frame is there, holding the connection for a short
    /// wait at a time; None when none came in this one.
    fn next_frame(&self, state: &mut State) -> Result<Option<Frame>, u32> {
        if let Some(code) = state.broken {
            return Err(code);
        }
        match decode(&state.incoming) {
            Ok(Some((frame, used))) => {
                state.incoming.drain(..used);
                return Ok(Some(frame));
            }
            Ok(None) => {}
            Err(()) => {
                state.broken = Some(errors::INVALID_SERVER_RESPONSE);
                return Err(errors::INVALID_SERVER_RESPONSE);
            }
        }
        state.wire.set_timeout(Some(POLL));
        let mut buffer = [0u8; 16 * 1024];
        match state.wire.receive(&mut buffer) {
            Ok(0) => {
                state.broken = Some(errors::CONNECTION_ABORTED);
                Err(errors::CONNECTION_ABORTED)
            }
            Ok(count) => {
                state.incoming.extend_from_slice(&buffer[..count]);
                Ok(None)
            }
            Err(errors::TIMEOUT) => Ok(None),
            Err(code) => {
                state.broken = Some(code);
                Err(code)
            }
        }
    }

    /// Handle a control frame: a ping answered, a pong dropped, a close
    /// kept (and answered when ours did not go yet). Whether it was one.
    fn control(state: &mut State, frame: &Frame) -> Result<bool, u32> {
        match frame.opcode {
            PING => {
                let bytes = encode(true, PONG, &frame.payload, Some(mask()));
                state.wire.send(&bytes)?;
                Ok(true)
            }
            PONG => Ok(true),
            CLOSE => {
                state.close_received = Some(parse_close(&frame.payload));
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Whether a receive would give something at once (a message, the
    /// server's close, the connection's end), reading what came within
    /// `wait`; pings and pongs that came are handled, data is left for the
    /// receive. For a thread that can come off the CPU while it waits.
    pub fn poll(&self, wait: Duration) -> bool {
        if self.cancelled.load(Ordering::SeqCst) {
            return true;
        }
        let mut state = self.lock();
        let mut read = false;
        loop {
            if state.delivering || state.close_received.is_some() || state.broken.is_some() {
                return true;
            }
            match decode(&state.incoming) {
                Ok(Some((frame, used))) => {
                    if frame.opcode < CLOSE {
                        return true;
                    }
                    state.incoming.drain(..used);
                    if let Err(code) = Self::control(&mut state, &frame) {
                        state.broken = Some(code);
                    }
                }
                Ok(None) if read => return false,
                Ok(None) => {
                    read = true;
                    state.wire.set_timeout(Some(wait));
                    let mut buffer = [0u8; 16 * 1024];
                    match state.wire.receive(&mut buffer) {
                        Ok(0) => state.broken = Some(errors::CONNECTION_ABORTED),
                        Ok(count) => state.incoming.extend_from_slice(&buffer[..count]),
                        Err(errors::TIMEOUT) => return false,
                        Err(code) => state.broken = Some(code),
                    }
                }
                Err(()) => state.broken = Some(errors::INVALID_SERVER_RESPONSE),
            }
        }
    }

    /// Up to `size` bytes of the message the server sends (waiting for
    /// one), or its close.
    pub fn receive(&self, size: usize) -> Result<Received, u32> {
        loop {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(errors::OPERATION_CANCELLED);
            }
            {
                let mut state = self.lock();
                // The rest of a frame given out in part.
                if state.delivering {
                    let count = size.min(state.current.len());
                    let bytes: Vec<u8> = state.current.drain(..count).collect();
                    let done = state.current.is_empty();
                    if done {
                        state.delivering = false;
                    }
                    let last = done && state.current_fin;
                    return Ok(Received::Data { binary: state.binary, bytes, last });
                }
                if state.close_received.is_some() {
                    return Ok(Received::Close);
                }
                if let Some(frame) = self.next_frame(&mut state)? {
                    if Self::control(&mut state, &frame)? {
                        if frame.opcode == CLOSE {
                            return Ok(Received::Close);
                        }
                        continue;
                    }
                    match frame.opcode {
                        TEXT | BINARY => state.binary = frame.opcode == BINARY,
                        _ => {}
                    }
                    state.current = frame.payload.into();
                    state.current_fin = frame.fin;
                    state.delivering = true;
                    if state.current.is_empty() {
                        // An empty frame: given out as it is.
                        state.delivering = false;
                        return Ok(Received::Data { binary: state.binary, bytes: Vec::new(), last: frame.fin });
                    }
                    continue;
                }
            }
            // Nothing yet: let a send in (a lock given back and taken at
            // once again is not fair to the thread waiting for it).
            std::thread::sleep(GAP);
        }
    }

    /// Wait for the server's close (data before it dropped), up to
    /// `timeout`.
    pub fn await_close(&self, timeout: Duration) -> Result<(u16, Vec<u8>), u32> {
        let polls = (timeout.as_millis() / POLL.as_millis().max(1)).max(1);
        for _ in 0..polls {
            if self.cancelled.load(Ordering::SeqCst) {
                return Err(errors::OPERATION_CANCELLED);
            }
            {
                let mut state = self.lock();
                if let Some(close) = state.close_received.clone() {
                    return Ok(close);
                }
                if state.delivering {
                    state.current.clear();
                    state.delivering = false;
                }
                if let Some(frame) = self.next_frame(&mut state)? {
                    Self::control(&mut state, &frame)?;
                    continue;
                }
            }
            std::thread::sleep(GAP);
        }
        Err(errors::TIMEOUT)
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    use super::*;
    use crate::win32::inet::client::Tcp;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn the_handshake_answer_is_rfc_6455s() {
        // RFC 6455, 1.3's example.
        assert_eq!(accept_for("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let key = new_key();
        assert_eq!(key.len(), 24);
        assert_ne!(key, new_key());
    }

    #[test]
    fn frames_are_made_and_read_in_every_length_form() {
        for length in [0usize, 5, 125, 126, 65535, 65536] {
            let payload: Vec<u8> = (0..length).map(|i| i as u8).collect();
            let masked = encode(true, BINARY, &payload, Some([1, 2, 3, 4]));
            assert_eq!(masked[1] & 0x80, 0x80, "a client's frame is masked");
            let (frame, used) = decode(&masked).unwrap().unwrap();
            assert_eq!((frame.fin, frame.opcode, used), (true, BINARY, masked.len()));
            assert_eq!(frame.payload, payload);
            let plain = encode(false, TEXT, &payload, None);
            let (frame, _) = decode(&plain).unwrap().unwrap();
            assert_eq!((frame.fin, frame.opcode, frame.payload.len()), (false, TEXT, length));
            // Short: not there yet.
            assert_eq!(decode(&plain[..plain.len() - 1]), Ok(None));
        }
        // RFC 6455, 5.7: "Hello", masked.
        let hello = [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
        assert_eq!(decode(&hello).unwrap().unwrap().0.payload, b"Hello");
        // Fragmented or long control frames, reserved bits, unknown opcodes.
        assert!(decode(&encode(false, PING, b"x", None)).is_err());
        assert!(decode(&encode(true, CLOSE, &[0; 126], None)).is_err());
        assert!(decode(&[0xC1, 0]).is_err());
        assert!(decode(&[0x83, 0]).is_err());
        assert_eq!(parse_close(&close_payload(1001, b"going")), (1001, b"going".to_vec()));
        assert_eq!(parse_close(&close_payload(NO_STATUS, b"x")), (NO_STATUS, Vec::new()));
    }

    /// A connected pair: ours (a Connection) and the server's socket.
    fn pair() -> (Connection, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (Connection::new(Box::new(Tcp(client)), Vec::new()), server)
    }

    fn read_frame(server: &mut TcpStream) -> Frame {
        let mut bytes = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            if let Ok(Some((frame, _))) = decode(&bytes) {
                return frame;
            }
            server.read_exact(&mut byte).unwrap();
            bytes.push(byte[0]);
        }
    }

    #[test]
    fn messages_are_given_in_pieces_the_size_asked_and_pings_answered() {
        let (connection, mut server) = pair();
        // A ping first (answered, not given), then a text in two frames.
        server.write_all(&encode(true, PING, b"p", None)).unwrap();
        server.write_all(&encode(false, TEXT, b"hello ", None)).unwrap();
        server.write_all(&encode(true, CONTINUATION, b"world", None)).unwrap();
        assert_eq!(connection.receive(4).unwrap(), Received::Data { binary: false, bytes: b"hell".to_vec(), last: false });
        assert_eq!(connection.receive(100).unwrap(), Received::Data { binary: false, bytes: b"o ".to_vec(), last: false });
        assert_eq!(connection.receive(100).unwrap(), Received::Data { binary: false, bytes: b"world".to_vec(), last: true });
        let pong = read_frame(&mut server);
        assert_eq!((pong.opcode, pong.payload.as_slice()), (PONG, &b"p"[..]));
        // A client's frames are masked; the server reads them.
        connection.send_frame(true, BINARY, &[1, 2, 3]).unwrap();
        assert_eq!(read_frame(&mut server), Frame { fin: true, opcode: BINARY, payload: vec![1, 2, 3] });
        // The server's close: kept, and every receive after gets it.
        server.write_all(&encode(true, CLOSE, &close_payload(1001, b"bye"), None)).unwrap();
        assert_eq!(connection.receive(10).unwrap(), Received::Close);
        assert_eq!(connection.close_status(), Some((1001, b"bye".to_vec())));
        assert_eq!(connection.receive(10).unwrap(), Received::Close);
    }

    #[test]
    fn a_poll_says_whether_a_receive_would_wait() {
        let (connection, mut server) = pair();
        assert!(!connection.poll(Duration::from_millis(5)), "nothing yet");
        // A ping alone: answered, and still nothing to receive.
        server.write_all(&encode(true, PING, b"1", None)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!connection.poll(Duration::from_millis(5)));
        assert_eq!(read_frame(&mut server).opcode, PONG);
        // Half a frame: not yet; all of it: yes, and the receive takes it.
        let frame = encode(true, TEXT, b"split", None);
        server.write_all(&frame[..3]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!connection.poll(Duration::from_millis(5)));
        server.write_all(&frame[3..]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(connection.poll(Duration::from_millis(5)));
        assert!(connection.poll(Duration::from_millis(5)), "left for the receive");
        assert_eq!(connection.receive(100).unwrap(), Received::Data { binary: false, bytes: b"split".to_vec(), last: true });
        assert!(!connection.poll(Duration::from_millis(5)));
        // The end of the connection: a receive would not wait.
        drop(server);
        std::thread::sleep(Duration::from_millis(50));
        assert!(connection.poll(Duration::from_millis(5)));
    }

    #[test]
    fn a_send_gets_in_while_a_receive_waits() {
        // The receive waits for the server, which answers only once the
        // send came: both on the connection at once.
        let (connection, mut server) = pair();
        let receiver = connection.clone();
        let waiting = std::thread::spawn(move || receiver.receive(100));
        std::thread::sleep(Duration::from_millis(120));
        connection.send_frame(true, TEXT, b"ping me").unwrap();
        let frame = read_frame(&mut server);
        server.write_all(&encode(true, TEXT, &frame.payload, None)).unwrap();
        assert_eq!(waiting.join().unwrap().unwrap(), Received::Data { binary: false, bytes: b"ping me".to_vec(), last: true });
        // A close: ours, then the server's awaited.
        connection.send_frame(true, CLOSE, &close_payload(NORMAL, b"done")).unwrap();
        assert!(connection.close_sent());
        assert_eq!(connection.send_frame(true, TEXT, b"late"), Err(errors::INCORRECT_HANDLE_STATE));
        let close = read_frame(&mut server);
        server.write_all(&encode(true, CLOSE, &close.payload, None)).unwrap();
        assert_eq!(connection.await_close(Duration::from_secs(5)).unwrap(), (NORMAL, b"done".to_vec()));
    }

    #[test]
    fn a_cancelled_or_ended_connection_ends_the_wait() {
        let (connection, server) = pair();
        let receiver = connection.clone();
        let waiting = std::thread::spawn(move || receiver.receive(100));
        std::thread::sleep(Duration::from_millis(80));
        connection.cancel();
        assert_eq!(waiting.join().unwrap(), Err(errors::OPERATION_CANCELLED));
        let (connection, server2) = pair();
        drop(server2);
        drop(server);
        assert_eq!(connection.receive(10), Err(errors::CONNECTION_ABORTED));
        assert_eq!(connection.send_frame(true, TEXT, b"x"), Err(errors::CONNECTION_ABORTED));
    }
}
