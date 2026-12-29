//! The SMB2 client against Windows' recorded answers and against the
//! in-process test server; the redirector through the file functions,
//! the WNet functions and CMD.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use super::client::{Client, Error, Logon};
use super::proto::{self, status, u16_at, u32_at, u64_at, Create, Header, HEADER};
use super::signing::Signer;
use super::testserver::{Connection, Share, State};
use crate::win32::inet::{ntlm, Wire};

// ── Windows' answers, recorded (testdata/smb479-windows.txt) ──

const RECORDED: &str = include_str!("testdata/smb479-windows.txt");

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

/// A recorded session's requests, each with the answers it had (none
/// for the READs whose answers the file leaves out).
fn exchanges(session: &str) -> Vec<(Vec<u8>, Vec<Vec<u8>>)> {
    let mut exchanges: Vec<(Vec<u8>, Vec<Vec<u8>>)> = Vec::new();
    for line in RECORDED.lines().filter(|l| !l.starts_with('#')) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 || fields[0] != session {
            continue;
        }
        let message = hex(fields[3]);
        if fields[1] == ">>" {
            exchanges.push((message, Vec::new()));
        } else {
            exchanges.last_mut().unwrap().1.push(message);
        }
    }
    assert!(!exchanges.is_empty(), "no session {session}");
    exchanges
}

/// A wire that answers each request with Windows' recorded answers to
/// the recorded request in its place, and keeps what was sent with what
/// Windows was sent.
struct Replay {
    exchanges: VecDeque<(Vec<u8>, Vec<Vec<u8>>)>,
    incoming: Vec<u8>,
    outgoing: VecDeque<u8>,
    sent: Arc<Mutex<Vec<(Vec<u8>, Vec<u8>)>>>,
}

impl Wire for Replay {
    fn send(&mut self, data: &[u8]) -> Result<(), u32> {
        self.incoming.extend_from_slice(data);
        while let Some(length) = proto::framed_length(&self.incoming) {
            if self.incoming.len() < 4 + length {
                break;
            }
            let ours: Vec<u8> = self.incoming.drain(..4 + length).skip(4).collect();
            let (theirs, answers) = self.exchanges.pop_front().expect("a request more than Windows had");
            self.sent.lock().unwrap().push((ours, theirs));
            for answer in answers {
                self.outgoing.extend(proto::frame(&answer));
            }
        }
        Ok(())
    }

    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, u32> {
        let n = buffer.len().min(self.outgoing.len());
        for (slot, byte) in buffer.iter_mut().zip(self.outgoing.drain(..n)) {
            *slot = byte;
        }
        Ok(n)
    }

    fn set_timeout(&mut self, _timeout: Option<core::time::Duration>) {}
}

/// The probe's logon: its throwaway account, its client challenge and
/// exported session key.
fn probe_logon() -> Logon {
    let mut context = ntlm::context_for("localhost", "runnervm8z2it");
    context.client_challenge = [1, 2, 3, 4, 5, 6, 7, 8];
    context.exported_session_key = [0x11; 16];
    context.target_name = "cifs/localhost".into();
    Logon { identity: ntlm::Identity::new("smb479u", "Smb479-Throwaway-Pw1!", "runnervm8z2it"), context }
}

fn status_of<T>(result: &Result<T, Error>) -> u32 {
    match result {
        Ok(_) => status::SUCCESS,
        Err(Error::Status(code)) => *code,
        Err(other) => panic!("not an answer: {other:?}"),
    }
}

fn file_id(message: &[u8], at: usize) -> [u8; 16] {
    message[at..at + 16].try_into().unwrap()
}

fn utf16_field(message: &[u8], offset_at: usize, length_at: usize) -> String {
    let offset = u16_at(message, offset_at).unwrap() as usize;
    let length = u16_at(message, length_at).unwrap() as usize;
    if length == 0 {
        return String::new();
    }
    proto::from_utf16(&message[offset..offset + length])
}

/// What replaying a session gave: the names listed, the files read.
#[derive(Default)]
struct Replayed {
    listed: Vec<String>,
    read: Vec<Vec<u8>>,
    differences: Vec<String>,
}

/// Drive the client through a recorded session's requests (decoded from
/// the recorded ones) against Windows' answers: each call must give
/// what Windows answered, and each request OTW sends must be the one the
/// probe sent, byte for byte (its signature too), but for the logon's
/// NTLM messages.
fn replay(session: &str) -> Replayed {
    let all = exchanges(session);
    let sent = Arc::new(Mutex::new(Vec::new()));
    // The requests whose answers were left out are not made (and their
    // message ids skipped).
    let mut kept = Vec::new();
    let mut skipped = false;
    for (request, answers) in all {
        if answers.is_empty() {
            skipped = true;
        } else {
            kept.push((request, answers, skipped));
            skipped = false;
        }
    }
    let wire = Replay { exchanges: kept.iter().map(|(r, a, _)| (r.clone(), a.clone())).collect(), incoming: Vec::new(), outgoing: VecDeque::new(), sent: sent.clone() };
    let first = &kept[0].0;
    let count = u16_at(first, HEADER + 2).unwrap() as usize;
    let dialects: Vec<u16> = (0..count).map(|i| u16_at(first, HEADER + 36 + 2 * i).unwrap()).collect();
    let guid: [u8; 16] = first[HEADER + 12..HEADER + 28].try_into().unwrap();
    let mut client = Client::negotiate(wire, &dialects, &guid).expect("NEGOTIATE");
    client.session_setup(&probe_logon()).expect("the logon");
    let mut out = Replayed::default();
    let b = HEADER;
    for (request, answers, skipped) in &kept[3..] {
        let h = Header::parse(request).unwrap();
        if *skipped {
            client.skip_to(h.message_id);
        }
        let expected = Header::parse(answers.last().unwrap()).unwrap().status;
        let tree = h.tree_id;
        let got = match h.command {
            proto::TREE_CONNECT => status_of(&client.tree_connect(&utf16_field(request, b + 4, b + 6))),
            proto::CREATE => {
                let create = Create {
                    access: u32_at(request, b + 24).unwrap(),
                    attributes: u32_at(request, b + 28).unwrap(),
                    share: u32_at(request, b + 32).unwrap(),
                    disposition: u32_at(request, b + 36).unwrap(),
                    options: u32_at(request, b + 40).unwrap(),
                };
                status_of(&client.create(tree, &utf16_field(request, b + 44, b + 46), &create))
            }
            proto::CLOSE => status_of(&client.close(tree, &file_id(request, b + 8))),
            proto::READ => {
                let result = client.read(tree, &file_id(request, b + 16), u64_at(request, b + 8).unwrap(), u32_at(request, b + 4).unwrap());
                match result {
                    // (The end of the file is no error to the client.)
                    Ok(data) if data.is_empty() && expected == status::END_OF_FILE => status::END_OF_FILE,
                    Ok(data) => {
                        out.read.push(data);
                        status::SUCCESS
                    }
                    other => status_of(&other),
                }
            }
            proto::WRITE => {
                let offset = u16_at(request, b + 2).unwrap() as usize;
                let length = u32_at(request, b + 4).unwrap() as usize;
                status_of(&client.write(tree, &file_id(request, b + 16), u64_at(request, b + 8).unwrap(), &request[offset..offset + length]))
            }
            proto::QUERY_DIRECTORY => {
                let result = client.query_directory(tree, &file_id(request, b + 8), request[b + 2], request[b + 3], &utf16_field(request, b + 24, b + 26));
                match result {
                    Ok(None) => status::NO_MORE_FILES,
                    Ok(Some(entries)) => {
                        out.listed.extend(entries.into_iter().map(|e| e.name));
                        status::SUCCESS
                    }
                    Err(error) => status_of::<()>(&Err(error)),
                }
            }
            proto::QUERY_INFO => status_of(&client.query_info(tree, &file_id(request, b + 24), request[b + 2], request[b + 3])),
            proto::SET_INFO => {
                let length = u32_at(request, b + 4).unwrap() as usize;
                let offset = u16_at(request, b + 8).unwrap() as usize;
                assert_eq!(request[b + 2], proto::INFO_FILE);
                status_of(&client.set_info(tree, &file_id(request, b + 16), request[b + 3], &request[offset..offset + length]))
            }
            proto::TREE_DISCONNECT => status_of(&client.tree_disconnect(tree)),
            proto::LOGOFF => status_of(&client.logoff()),
            other => panic!("command {other:#x} in the recording"),
        };
        // NO_SUCH_FILE ends a search as NO_MORE_FILES does.
        let expected = if expected == status::NO_SUCH_FILE && h.command == proto::QUERY_DIRECTORY { status::NO_MORE_FILES } else { expected };
        assert_eq!(got, expected, "{session}: answer to message {} (command {:#x})", h.message_id, h.command);
    }
    for (ours, theirs) in sent.lock().unwrap().iter() {
        let h = Header::parse(theirs).unwrap();
        if h.command == proto::SESSION_SETUP {
            continue;
        }
        // The probe asked for a CLOSE's attributes (POSTQUERY_ATTRIB) all
        // but once: a CLOSE that differs only there (and so in its
        // signature) is the same request.
        let close_flags_only = h.command == proto::CLOSE && ours.len() == theirs.len() && ours.iter().zip(theirs).enumerate().all(|(i, (a, b))| a == b || (48..68).contains(&i));
        if ours != theirs && !close_flags_only {
            // (Where, the signatures left out.)
            let at = ours.iter().zip(theirs).enumerate().position(|(i, (a, b))| a != b && !(48..64).contains(&i)).unwrap_or(ours.len().min(theirs.len()));
            let near = |m: &[u8]| m.get(at.saturating_sub(4)..(at + 8).min(m.len())).map(|b| b.iter().map(|x| format!("{x:02x}")).collect::<String>()).unwrap_or_default();
            out.differences.push(format!("message {} (command {:#x}): differs at byte {at} (ours {} bytes {}, Windows' {} bytes {})", h.message_id, h.command, ours.len(), near(ours), theirs.len(), near(theirs)));
        }
    }
    out
}

#[test]
fn smb2_1_session_with_windows_replays_byte_for_byte() {
    // Dialect 2.1, signed with HMAC-SHA256 (Windows requires signing).
    let replayed = replay("smb21");
    assert_eq!(replayed.differences, Vec::<String>::new());
    for name in [".", "..", "big.bin", "hello.txt", "sub"] {
        assert!(replayed.listed.iter().any(|n| n == name), "{name} listed: {:?}", replayed.listed);
    }
    assert_eq!(replayed.read.first().map(Vec::as_slice), Some(&b"Hello from the share\r\n"[..]));
}

#[test]
fn smb3_0_2_session_with_windows_replays_byte_for_byte() {
    // Dialect 3.0.2, signed with AES-CMAC under the derived key.
    let replayed = replay("smb302");
    assert_eq!(replayed.differences, Vec::<String>::new());
    assert!(replayed.listed.iter().any(|n| n == "hello.txt"));
}

#[test]
fn windows_signs_its_answers_as_the_signer_does() {
    for (session, dialect) in [("smb21", proto::SMB_210), ("smb302", proto::SMB_302)] {
        let signer = Signer::new(dialect, &[0x11; 16]);
        let mut checked = 0;
        for (_, answers) in exchanges(session) {
            for answer in answers {
                let h = Header::parse(&answer).unwrap();
                if h.flags & proto::FLAG_SIGNED == 0 {
                    continue;
                }
                assert!(signer.verify(&answer), "{session}: message {} (command {:#x})", h.message_id, h.command);
                let mut changed = answer.clone();
                *changed.last_mut().unwrap() ^= 1;
                assert!(!signer.verify(&changed));
                checked += 1;
            }
        }
        assert!(checked > 40, "{session}: {checked} signed answers");
    }
}

#[test]
fn windows_s_negotiate_answer_requires_signing() {
    let (_, answers) = &exchanges("smb302")[0];
    let negotiated = proto::Negotiated::parse(&answers[0]).unwrap();
    assert_eq!(negotiated.dialect, proto::SMB_302);
    assert_eq!(negotiated.security_mode, proto::SIGNING_ENABLED | proto::SIGNING_REQUIRED);
    assert_eq!(negotiated.capabilities, 7);
    assert_eq!((negotiated.max_transact, negotiated.max_read, negotiated.max_write), (8 << 20, 8 << 20, 8 << 20));
}

#[test]
fn smb3_signing_key_is_windows_s() {
    // SP800-108 in counter mode, "SMB2AESCMAC\0" and "SmbSign\0": the key
    // Windows signed the 3.0.2 session with (session key 0x11 x 16).
    assert_eq!(super::signing::kdf(&[0x11; 16], b"SMB2AESCMAC\0", b"SmbSign\0"), hex("475ef3a477bf873ce3770ad9fe1ad93e")[..]);
}

#[test]
fn windows_refuses_a_wrong_password_and_its_guest() {
    for (session, code) in [("wrong-password", status::LOGON_FAILURE), ("guest", status::ACCOUNT_DISABLED)] {
        let kept = exchanges(session);
        let first = &kept[0].0;
        let count = u16_at(first, HEADER + 2).unwrap() as usize;
        let dialects: Vec<u16> = (0..count).map(|i| u16_at(first, HEADER + 36 + 2 * i).unwrap()).collect();
        let guid: [u8; 16] = first[HEADER + 12..HEADER + 28].try_into().unwrap();
        let wire = Replay { exchanges: kept.into_iter().collect(), incoming: Vec::new(), outgoing: VecDeque::new(), sent: Arc::default() };
        let mut client = Client::negotiate(wire, &dialects, &guid).unwrap();
        let result = client.session_setup(&probe_logon());
        assert_eq!(status_of(&result), code, "{session}");
        assert_eq!(super::win32_error(code), if code == status::LOGON_FAILURE { 1326 } else { 1331 });
    }
}

// ── The in-process server ──

fn server(require_signing: bool) -> Arc<Mutex<State>> {
    let share = Share::new().file("hello.txt", b"Hello from the share\r\n").dir("sub").file("sub\\inner.txt", b"inner");
    let mut state = State::new().share("data", share);
    state.require_signing = require_signing;
    Arc::new(Mutex::new(state))
}

fn alice() -> Logon {
    let context = ntlm::context_for("srv", "otwpc");
    Logon { identity: ntlm::Identity::new("alice", "Secret-1!", "otwpc"), context }
}

fn connected(state: &Arc<Mutex<State>>, dialects: &[u16]) -> Client<Connection> {
    let mut client = Client::negotiate(Connection::new(state.clone()), dialects, &[7; 16]).unwrap();
    client.session_setup(&alice()).unwrap();
    client
}

fn open(client: &mut Client<Connection>, tree: u32, name: &str, disposition: u32, options: u32) -> Result<proto::Opened, Error> {
    client.create(tree, name, &Create { access: proto::GENERIC_READ | proto::GENERIC_WRITE | proto::DELETE, attributes: 0, share: proto::SHARE_ALL, disposition, options })
}

#[test]
fn every_dialect_lists_reads_and_writes_a_share() {
    for dialect in proto::DIALECTS {
        for signing in [false, true] {
            let state = server(signing);
            let mut client = connected(&state, &[dialect]);
            assert_eq!(client.dialect(), dialect);
            assert_eq!(client.signing(), signing, "signs when the server requires it");
            let (tree, kind) = client.tree_connect("\\\\srv\\data").unwrap();
            assert_eq!(kind, proto::SHARE_DISK);
            let root = open(&mut client, tree, "", proto::FILE_OPEN, proto::FILE_DIRECTORY_FILE).unwrap();
            let names: Vec<String> = client.list(tree, &root.file_id, "*").unwrap().into_iter().map(|e| e.name).collect();
            assert_eq!(names, [".", "..", "hello.txt", "sub"], "{dialect:#x}");
            client.close(tree, &root.file_id).unwrap();
            let file = open(&mut client, tree, "hello.txt", proto::FILE_OPEN, 0).unwrap();
            assert_eq!(file.info.size, 22);
            assert_eq!(client.read_all(tree, &file.file_id).unwrap(), b"Hello from the share\r\n");
            client.close(tree, &file.file_id).unwrap();
            // A file bigger than one READ or WRITE.
            let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
            let file = open(&mut client, tree, "big.bin", proto::FILE_CREATE, proto::FILE_NON_DIRECTORY_FILE).unwrap();
            client.write(tree, &file.file_id, 0, &big).unwrap();
            assert_eq!(client.read_all(tree, &file.file_id).unwrap(), big);
            client.close(tree, &file.file_id).unwrap();
            let state = state.lock().unwrap();
            assert_eq!(state.shares["data"].get("big.bin").unwrap().data, big);
            assert_eq!(state.signed_requests > 0, signing, "requests signed only when required");
        }
    }
}

#[test]
fn a_wrong_password_and_a_missing_share_are_refused() {
    let state = server(true);
    let mut client = Client::negotiate(Connection::new(state.clone()), &proto::DIALECTS, &[7; 16]).unwrap();
    let mut wrong = alice();
    wrong.identity = ntlm::Identity::new("alice", "wrong", "otwpc");
    assert_eq!(status_of(&client.session_setup(&wrong)), status::LOGON_FAILURE);
    let mut client = connected(&state, &proto::DIALECTS);
    assert_eq!(status_of(&client.tree_connect("\\\\srv\\nosuch")), status::BAD_NETWORK_NAME);
    let (tree, _) = client.tree_connect("\\\\srv\\data").unwrap();
    assert_eq!(status_of(&open(&mut client, tree, "nosuch.txt", proto::FILE_OPEN, 0)), status::OBJECT_NAME_NOT_FOUND);
    assert_eq!(status_of(&open(&mut client, tree, "nosuch\\x.txt", proto::FILE_OPEN, 0)), status::OBJECT_PATH_NOT_FOUND);
    assert_eq!(status_of(&open(&mut client, tree, "hello.txt", proto::FILE_CREATE, 0)), status::OBJECT_NAME_COLLISION);
}

#[test]
fn a_guest_session_is_not_used_where_signing_is_required() {
    for (require, ok) in [(true, false), (false, true)] {
        let state = server(require);
        state.lock().unwrap().guest = true;
        let mut client = Client::negotiate(Connection::new(state.clone()), &proto::DIALECTS, &[7; 16]).unwrap();
        let mut stranger = alice();
        stranger.identity = ntlm::Identity::new("stranger", "x", "otwpc");
        let result = client.session_setup(&stranger);
        assert_eq!(result.is_ok(), ok, "{result:?}");
        if ok {
            assert!(!client.signing(), "a guest signs nothing");
        }
    }
}

#[test]
fn an_interim_pending_answer_is_waited_past() {
    let state = server(true);
    let mut client = connected(&state, &proto::DIALECTS);
    let (tree, _) = client.tree_connect("\\\\srv\\data").unwrap();
    state.lock().unwrap().pend_next_create = true;
    let file = open(&mut client, tree, "hello.txt", proto::FILE_OPEN, 0).unwrap();
    assert_eq!(file.info.size, 22);
    // The next request still gets its own answer.
    client.close(tree, &file.file_id).unwrap();
}

#[test]
fn an_answer_with_a_bad_signature_is_refused() {
    // A wire that changes a byte of each answer after the logon.
    struct Tamper(Connection, usize);
    impl Wire for Tamper {
        fn send(&mut self, data: &[u8]) -> Result<(), u32> {
            self.1 += 1;
            self.0.send(data)
        }
        fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, u32> {
            let n = self.0.receive(buffer)?;
            if self.1 > 3 && n > 64 {
                buffer[n - 1] ^= 0xff;
            }
            Ok(n)
        }
        fn set_timeout(&mut self, _timeout: Option<core::time::Duration>) {}
    }
    let state = server(true);
    let mut client = Client::negotiate(Tamper(Connection::new(state.clone()), 0), &proto::DIALECTS, &[7; 16]).unwrap();
    client.session_setup(&alice()).unwrap();
    assert!(matches!(client.tree_connect("\\\\srv\\data"), Err(Error::Protocol)));
}

// ── The redirector, through the file functions, WNet and CMD ──

use crate::win32::nt6::testing::{self, Sparse};
use crate::win32::{ApiContext, GuestMemory};

/// A process logged on as alice (whose password the server knows), its
/// redirector reaching `srv` (the test server) and no other server.
pub(super) fn machine(require_signing: bool) ->(Arc<Mutex<State>>, ApiContext, Sparse) {
    let state = server(require_signing);
    let reach = state.clone();
    super::redirector::connect_for_tests(move |server| {
        if server.eq_ignore_ascii_case("srv") {
            Ok(Box::new(Connection::new(reach.clone())) as Box<dyn Wire>)
        } else {
            Err(crate::win32::netfs::errors::BAD_NETPATH)
        }
    });
    let (ctx, memory) = testing::x86();
    let token = crate::win32::security::Token::user("alice", crate::win32::security::Sid::parse("S-1-5-21-1-2-3-1000").unwrap(), true, "C:\\Users\\alice", true);
    ctx.shared.borrow_mut().token = token.clone();
    crate::win32::security::store::begin_session(token);
    crate::win32::security::store::remember_logon_password("Secret-1!");
    (state, ctx, memory)
}

const PATH: u32 = 0x1000;
const OUT: u32 = 0x3000;

fn ansi(memory: &mut Sparse, text: &str) -> u32 {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    memory.write_bytes(PATH, &bytes);
    PATH
}

fn k32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    testing::call32(ctx, memory, "KERNEL32.dll", name, args) as u32
}

fn error(ctx: &ApiContext) -> u32 {
    testing::last_error(ctx)
}

#[test]
fn unc_paths_work_in_the_file_functions() {
    let (state, ctx, mut m) = machine(true);
    let _c = crate::win32::crt::TestDir::drive("smb-files").kept();
    // Attributes, as Windows answers them (measured).
    let p = ansi(&mut m, "\\\\srv\\data\\hello.txt");
    assert_eq!(k32(&ctx, &mut m, "GetFileAttributesA", &[p]), 0x20);
    let p = ansi(&mut m, "\\\\srv\\data");
    assert_eq!(k32(&ctx, &mut m, "GetFileAttributesA", &[p]), 0x10);
    let p = ansi(&mut m, "\\\\srv\\data\\nosuch.txt");
    assert_eq!((k32(&ctx, &mut m, "GetFileAttributesA", &[p]), error(&ctx)), (u32::MAX, 2));
    let p = ansi(&mut m, "\\\\srv\\data\\nosuch\\x.txt");
    assert_eq!((k32(&ctx, &mut m, "GetFileAttributesA", &[p]), error(&ctx)), (u32::MAX, 3));
    let p = ansi(&mut m, "\\\\srv\\nosuch\\x.txt");
    assert_eq!((k32(&ctx, &mut m, "GetFileAttributesA", &[p]), error(&ctx)), (u32::MAX, 67));
    let p = ansi(&mut m, "\\\\srv\\");
    assert_eq!((k32(&ctx, &mut m, "GetFileAttributesA", &[p]), error(&ctx)), (u32::MAX, 161));
    let p = ansi(&mut m, "\\\\nowhere\\x\\y.txt");
    assert_eq!((k32(&ctx, &mut m, "GetFileAttributesA", &[p]), error(&ctx)), (u32::MAX, 53));

    // Read a file through a handle.
    let p = ansi(&mut m, "\\\\srv\\data\\hello.txt");
    let handle = k32(&ctx, &mut m, "CreateFileA", &[p, 0x8000_0000, 1, 0, 3, 0x80, 0]);
    assert_ne!(handle, u32::MAX, "error {}", error(&ctx));
    assert_eq!(k32(&ctx, &mut m, "GetFileSize", &[handle, 0]), 22);
    assert_eq!(k32(&ctx, &mut m, "ReadFile", &[handle, OUT, 100, OUT - 8, 0]), 1);
    assert_eq!(m.read_bytes(OUT, 22).unwrap(), b"Hello from the share\r\n");
    assert_eq!(k32(&ctx, &mut m, "CloseHandle", &[handle]), 1);

    // Write one: what was written is on the server once it is closed.
    let p = ansi(&mut m, "\\\\srv\\data\\sub\\new.txt");
    let handle = k32(&ctx, &mut m, "CreateFileA", &[p, 0x4000_0000, 0, 0, 1, 0x80, 0]);
    assert_ne!(handle, u32::MAX, "error {}", error(&ctx));
    m.write_bytes(OUT, b"written");
    assert_eq!(k32(&ctx, &mut m, "WriteFile", &[handle, OUT, 7, OUT + 0x100, 0]), 1);
    assert_eq!(k32(&ctx, &mut m, "CloseHandle", &[handle]), 1);
    assert_eq!(state.lock().unwrap().shares["data"].get("sub\\new.txt").unwrap().data, b"written");
    // CREATE_NEW of a file there: ERROR_FILE_EXISTS.
    let handle = k32(&ctx, &mut m, "CreateFileA", &[p, 0x4000_0000, 0, 0, 1, 0x80, 0]);
    assert_eq!((handle, error(&ctx)), (u32::MAX, 80));
    // OPEN_ALWAYS of one: ERROR_ALREADY_EXISTS, and a handle.
    let handle = k32(&ctx, &mut m, "CreateFileA", &[p, 0x8000_0000, 0, 0, 4, 0x80, 0]);
    assert_ne!(handle, u32::MAX);
    assert_eq!(error(&ctx), 183);
    k32(&ctx, &mut m, "CloseHandle", &[handle]);

    // Rename, folders, delete.
    let from = "\\\\srv\\data\\sub\\new.txt\0\\\\srv\\data\\sub\\moved.txt\0";
    m.write_bytes(PATH, from.as_bytes());
    assert_eq!(k32(&ctx, &mut m, "MoveFileA", &[PATH, PATH + 23]), 1, "error {}", error(&ctx));
    assert!(state.lock().unwrap().shares["data"].get("sub\\moved.txt").is_some());
    let p = ansi(&mut m, "\\\\srv\\data\\made");
    assert_eq!(k32(&ctx, &mut m, "CreateDirectoryA", &[p, 0]), 1);
    assert_eq!((k32(&ctx, &mut m, "CreateDirectoryA", &[p, 0]), error(&ctx)), (0, 183));
    assert_eq!(k32(&ctx, &mut m, "GetFileAttributesA", &[p]), 0x10);
    assert_eq!(k32(&ctx, &mut m, "RemoveDirectoryA", &[p]), 1);
    let p = ansi(&mut m, "\\\\srv\\data\\sub");
    assert_eq!((k32(&ctx, &mut m, "RemoveDirectoryA", &[p]), error(&ctx)), (0, 145));
    let p = ansi(&mut m, "\\\\srv\\data\\sub\\moved.txt");
    assert_eq!(k32(&ctx, &mut m, "DeleteFileA", &[p]), 1);
    assert_eq!((k32(&ctx, &mut m, "DeleteFileA", &[p]), error(&ctx)), (0, 2));
}

#[test]
fn a_search_of_a_share_lists_what_the_server_lists() {
    let (_state, ctx, mut m) = machine(true);
    let _c = crate::win32::crt::TestDir::drive("smb-find").kept();
    let p = ansi(&mut m, "\\\\srv\\data\\*");
    let find = k32(&ctx, &mut m, "FindFirstFileA", &[p, OUT]);
    assert_ne!(find, u32::MAX, "error {}", error(&ctx));
    let mut names = Vec::new();
    loop {
        let name = m.read_bytes(OUT + 44, 260).unwrap();
        names.push(String::from_utf8_lossy(&name[..name.iter().position(|&b| b == 0).unwrap()]).into_owned());
        if k32(&ctx, &mut m, "FindNextFileA", &[find, OUT]) == 0 {
            assert_eq!(error(&ctx), 18);
            break;
        }
    }
    assert_eq!(k32(&ctx, &mut m, "FindClose", &[find]), 1);
    // `.` and `..` at the share's root too, as Windows lists them.
    assert_eq!(names, [".", "..", "hello.txt", "sub"]);
    let p = ansi(&mut m, "\\\\srv\\data\\*.txt");
    let find = k32(&ctx, &mut m, "FindFirstFileA", &[p, OUT]);
    assert_eq!(m.read_bytes(OUT + 32, 4).unwrap(), 22u32.to_le_bytes(), "nFileSizeLow");
    k32(&ctx, &mut m, "FindClose", &[find]);
    // Measured: nothing matched 2, a missing folder 3, a missing share
    // and a server's `*` 67.
    for (pattern, code) in [("\\\\srv\\data\\nosuch*", 2), ("\\\\srv\\data\\nosuchdir\\*", 3), ("\\\\srv\\nosuch\\*", 67), ("\\\\srv\\*", 67), ("\\\\srv\\data", 2)] {
        let p = ansi(&mut m, pattern);
        assert_eq!((k32(&ctx, &mut m, "FindFirstFileA", &[p, OUT]), error(&ctx)), (u32::MAX, code), "{pattern}");
    }
}

#[test]
fn a_share_s_root_is_a_remote_drive_with_its_volume() {
    let (_state, ctx, mut m) = machine(true);
    let _c = crate::win32::crt::TestDir::drive("smb-volume").kept();
    // Measured: the root with its `\` is DRIVE_REMOTE; without it, or a
    // missing share, DRIVE_NO_ROOT_DIR.
    for (path, kind) in [("\\\\srv\\data\\", 4), ("\\\\srv\\data", 1), ("\\\\srv\\nosuch\\", 1), ("\\\\srv\\", 1)] {
        let p = ansi(&mut m, path);
        assert_eq!(k32(&ctx, &mut m, "GetDriveTypeA", &[p]), kind, "{path}");
    }
    let p = ansi(&mut m, "\\\\srv\\data\\");
    assert_eq!(k32(&ctx, &mut m, "GetVolumeInformationA", &[p, OUT, 64, OUT + 0x100, OUT + 0x104, OUT + 0x108, OUT + 0x200, 64]), 1, "error {}", error(&ctx));
    assert_eq!(m.read_u32(OUT + 0x104), Some(255));
    let p = ansi(&mut m, "\\\\srv\\data");
    assert_eq!((k32(&ctx, &mut m, "GetVolumeInformationA", &[p, OUT, 64, 0, 0, 0, 0, 0]), error(&ctx)), (0, 123));
}

/// A NETRESOURCEA for a disk at 0x5000, its names after it.
fn net_resource(m: &mut Sparse, local: Option<&str>, remote: &str) -> u32 {
    let mut bytes = vec![0u8; 32];
    bytes[4] = 1;
    m.write_bytes(0x5000, &bytes);
    if let Some(local) = local {
        m.write_bytes(0x5100, format!("{local}\0").as_bytes());
        m.write_u32(0x5010, 0x5100);
    }
    m.write_bytes(0x5200, format!("{remote}\0").as_bytes());
    m.write_u32(0x5014, 0x5200);
    0x5000
}

fn mpr(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    testing::call32(ctx, memory, "MPR.dll", name, args) as u32
}

#[test]
fn wnet_maps_a_drive_letter_to_a_share_as_windows_does() {
    let (_state, ctx, mut m) = machine(true);
    let _c = crate::win32::crt::TestDir::drive("smb-wnet").kept();
    let r = net_resource(&mut m, Some("Z:"), "\\\\srv\\data\\");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 0);
    // The letter is taken now.
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 85);
    // Through the drive.
    let p = ansi(&mut m, "Z:\\hello.txt");
    assert_eq!(k32(&ctx, &mut m, "GetFileAttributesA", &[p]), 0x20);
    let p = ansi(&mut m, "z:\\");
    assert_eq!(k32(&ctx, &mut m, "GetDriveTypeA", &[p]), 4);
    assert_ne!(k32(&ctx, &mut m, "GetLogicalDrives", &[]) & (1 << 25), 0);
    // WNetGetConnection: the share; too small a buffer, 234 and the size.
    m.write_bytes(0x5300, b"Z:\0");
    m.write_u32(0x5400, 64);
    assert_eq!(mpr(&ctx, &mut m, "WNetGetConnectionA", &[0x5300, 0x5500, 0x5400]), 0);
    assert_eq!(m.read_bytes(0x5500, 11).unwrap(), b"\\\\srv\\data\0");
    m.write_u32(0x5400, 4);
    assert_eq!(mpr(&ctx, &mut m, "WNetGetConnectionA", &[0x5300, 0x5500, 0x5400]), 234);
    assert_eq!(m.read_u32(0x5400), Some(11));
    for (name, code) in [("Y:", 2250), ("C:", 2250), ("Z", 1200), ("Z:\\", 1200)] {
        m.write_bytes(0x5300, format!("{name}\0").as_bytes());
        m.write_u32(0x5400, 64);
        assert_eq!(mpr(&ctx, &mut m, "WNetGetConnectionA", &[0x5300, 0x5500, 0x5400]), code, "{name}");
    }
    // Errors as Windows gives them.
    let r = net_resource(&mut m, Some("Y:"), "\\\\srv\\nosuch");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 67);
    let r = net_resource(&mut m, Some("Y:"), "\\\\nowhere\\x");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 67);
    let r = net_resource(&mut m, Some("Y"), "\\\\srv\\data");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 1200);
    let r = net_resource(&mut m, Some("C:"), "\\\\srv\\data");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 85);
    // Another user's credentials to a server already connected to.
    m.write_bytes(0x5600, b"bob\0pw\0");
    let r = net_resource(&mut m, Some("Y:"), "\\\\srv\\data");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0x5604, 0x5600, 0]), 1219);
    // A connection with no drive.
    let r = net_resource(&mut m, None, "\\\\srv\\data");
    assert_eq!(mpr(&ctx, &mut m, "WNetAddConnection2A", &[r, 0, 0, 0]), 0);
    m.write_bytes(0x5300, b"\\\\srv\\data\0");
    assert_eq!(mpr(&ctx, &mut m, "WNetCancelConnection2A", &[0x5300, 0, 1]), 0);
    // Not while a file is open on it, unless forced (measured: 2401).
    let p = ansi(&mut m, "Z:\\hello.txt");
    let handle = k32(&ctx, &mut m, "CreateFileA", &[p, 0x8000_0000, 1, 0, 3, 0x80, 0]);
    assert_ne!(handle, u32::MAX);
    m.write_bytes(0x5300, b"z:\0");
    assert_eq!(mpr(&ctx, &mut m, "WNetCancelConnection2A", &[0x5300, 0, 0]), 2401);
    k32(&ctx, &mut m, "CloseHandle", &[handle]);
    // Cancelled, the drive is gone.
    m.write_bytes(0x5300, b"z:\0");
    assert_eq!(mpr(&ctx, &mut m, "WNetCancelConnection2A", &[0x5300, 0, 1]), 0);
    assert_eq!(mpr(&ctx, &mut m, "WNetCancelConnection2A", &[0x5300, 0, 1]), 2250);
    let p = ansi(&mut m, "Z:\\hello.txt");
    assert_eq!(k32(&ctx, &mut m, "GetFileAttributesA", &[p]), u32::MAX);
    assert_eq!(k32(&ctx, &mut m, "GetLogicalDrives", &[]) & (1 << 25), 0);
    // WNetGetLastError: no provider's error.
    assert_eq!(mpr(&ctx, &mut m, "WNetGetLastErrorA", &[0x5700, 0x5800, 16, 0x5900, 16]), 0);
    assert_eq!(m.read_u32(0x5700), Some(0));
}

#[test]
fn wnet_takes_the_64_bit_layout_of_netresource() {
    let (_state, _ctx, _m) = machine(false);
    let (ctx, mut m) = testing::x64();
    ctx.shared.borrow_mut().token = crate::win32::security::store::session().unwrap();
    let mut bytes = vec![0u8; 48];
    bytes[4] = 1;
    bytes[16..20].copy_from_slice(&0x5100u32.to_le_bytes());
    bytes[24..28].copy_from_slice(&0x5200u32.to_le_bytes());
    m.write_bytes(0x5000, &bytes);
    m.write_bytes(0x5100, &testing::wide("X:"));
    m.write_bytes(0x5200, &testing::wide("\\\\srv\\data"));
    assert_eq!(testing::call(&ctx, &mut m, "WNetAddConnection2W", &[0x5000, 0, 0, 0]), 0);
    assert_eq!(crate::win32::netfs::redirector().unwrap().connection_of('X').as_deref(), Some("\\\\srv\\data"));
}

/// Run `cmd /c line` on the Win32 host, its output and errors redirected
/// to files on drive C:: (exit code, stdout, stderr).
fn cmd(ctx: &ApiContext, memory: &mut Sparse, root: &std::path::Path, line: &str) -> (u32, String, String) {
    let mut host = crate::win32::console::cmdhost::Win32Host::new(ctx, memory);
    let code = crate::win32::cmd::Cmd::new(&mut host).main(&format!("/c ({line}) >C:\\out.txt 2>C:\\err.txt"));
    let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap_or_default();
    (code, read("out.txt"), read("err.txt"))
}

#[test]
fn cmd_pushd_popd_and_net_use_on_a_share() {
    let (_state, ctx, mut m) = machine(true);
    let root = crate::win32::crt::TestDir::drive("smb-cmd").kept();
    ctx.shared.borrow_mut().current_dir = b"C:\\".to_vec();
    // pushd maps the last free letter; popd lets it go (measured).
    let (code, out, err) = cmd(&ctx, &mut m, &root, "pushd \\\\srv\\data\\sub & cd & dir /b & popd & cd");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "Z:\\sub\r\ninner.txt\r\nC:\\\r\n", ""));
    assert_eq!(crate::win32::netfs::redirector().unwrap().connections(), []);
    let (code, _, err) = cmd(&ctx, &mut m, &root, "pushd \\\\srv\\nosuch");
    assert_eq!((code, err.as_str()), (1, "The network name cannot be found.\r\n"));
    let (code, _, err) = cmd(&ctx, &mut m, &root, "pushd \\\\srv\\data\\nosuchdir");
    assert_eq!((code, err.as_str()), (1, "The system cannot find the path specified.\r\n"));
    assert_eq!(crate::win32::netfs::redirector().unwrap().connections(), []);

    // net use, with Windows' texts.
    let (_, out, _) = cmd(&ctx, &mut m, &root, "net use");
    assert_eq!(out, "New connections will be remembered.\r\n\r\nThere are no entries in the list.\r\n\r\n");
    let (code, out, _) = cmd(&ctx, &mut m, &root, "net use Z: \\\\srv\\data Secret-1! /user:alice");
    assert_eq!((code, out.as_str()), (0, "The command completed successfully.\r\n\r\n"));
    let (_, out, _) = cmd(&ctx, &mut m, &root, "net use * \\\\srv\\data");
    assert_eq!(out, "Drive Y: is now connected to \\\\srv\\data.\r\n\r\nThe command completed successfully.\r\n\r\n");
    let (_, out, _) = cmd(&ctx, &mut m, &root, "net use");
    assert_eq!(
        out,
        "New connections will be remembered.\r\n\r\n\r\nStatus       Local     Remote                    Network\r\n\r\n\
         -------------------------------------------------------------------------------\r\n\
         OK           Y:        \\\\srv\\data                Microsoft Windows Network\r\n\
         OK           Z:        \\\\srv\\data                Microsoft Windows Network\r\n\
         The command completed successfully.\r\n\r\n"
    );
    let (_, out, _) = cmd(&ctx, &mut m, &root, "net use Z:");
    assert_eq!(out, "Local name        Z:\r\nRemote name       \\\\srv\\data\r\nResource type     Disk\r\nStatus            OK\r\n# Opens           0\r\n# Connections     1\r\nThe command completed successfully.\r\n\r\n");
    let (_, out, _) = cmd(&ctx, &mut m, &root, "type Z:\\hello.txt");
    assert_eq!(out, "Hello from the share\r\n");
    let (code, _, err) = cmd(&ctx, &mut m, &root, "net use Q: \\\\srv\\data wrong /user:alice");
    assert_eq!(code, 2);
    assert!(err.starts_with("System error 1219 has occurred.\r\n\r\nMultiple connections"), "{err}");
    let (code, _, err) = cmd(&ctx, &mut m, &root, "net use Q: \\\\srv\\nosuch");
    assert_eq!((code, err.as_str()), (2, "System error 67 has occurred.\r\n\r\nThe network name cannot be found.\r\n\r\n"));
    let (code, out, _) = cmd(&ctx, &mut m, &root, "net use Y: /delete");
    assert_eq!((code, out.as_str()), (0, "Y: was deleted successfully.\r\n\r\n"));
    let (code, _, err) = cmd(&ctx, &mut m, &root, "net use Y: /delete");
    assert_eq!((code, err.as_str()), (2, "The network connection could not be found.\r\n\r\nMore help is available by typing NET HELPMSG 2250.\r\n\r\n"));
    let (_, out, _) = cmd(&ctx, &mut m, &root, "net use * /delete /y");
    assert_eq!(out, "You have these remote connections:\r\n\r\n    Z:              \\\\srv\\data\r\nContinuing will cancel the connections.\r\n\r\nThe command completed successfully.\r\n\r\n");
    assert_eq!(crate::win32::netfs::redirector().unwrap().connections(), []);
}
