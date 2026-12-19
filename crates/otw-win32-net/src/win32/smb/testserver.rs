//! An SMB2 server for the tests, in the process: a [`Wire`] that answers
//! what is sent to it, from shares held in memory. It speaks what OTW's
//! client asks for ([MS-SMB2]'s negotiate, session setup with NTLMv2 in
//! SPNEGO checked against the users' passwords, tree connect, create,
//! close, read, write, query directory, query and set info, tree
//! disconnect, logoff), signs its answers and checks the client's
//! signatures when it requires signing, and can answer a request first
//! with an interim STATUS_PENDING.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use super::proto::{self, status, u16_at, u32_at, u64_at, Header, HEADER};
use super::signing::Signer;
use crate::win32::inet::{ntlm, spnego, Wire};

/// A file or folder of a share.
#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub directory: bool,
    pub data: Vec<u8>,
    pub attributes: u32,
}

/// The time every file has (2026-01-02 03:04:05 UTC).
pub const TIME: u64 = 134_118_026_450_000_000;

/// A share: its nodes by their path from its root (`sub\a.txt`), in
/// lower case; the root is "".
#[derive(Clone, Debug, Default)]
pub struct Share {
    pub nodes: BTreeMap<String, Node>,
}

impl Share {
    pub fn new() -> Share {
        let mut share = Share::default();
        share.nodes.insert(String::new(), Node { directory: true, attributes: 0x10, ..Node::default() });
        share
    }

    pub fn file(mut self, path: &str, data: &[u8]) -> Share {
        self.put(path, false, data);
        self
    }

    pub fn dir(mut self, path: &str) -> Share {
        self.put(path, true, &[]);
        self
    }

    fn put(&mut self, path: &str, directory: bool, data: &[u8]) {
        let name = path.rsplit('\\').next().unwrap_or(path).to_string();
        let attributes = if directory { 0x10 } else { 0x20 };
        self.nodes.insert(path.to_lowercase(), Node { name, directory, data: data.to_vec(), attributes });
    }

    pub fn get(&self, path: &str) -> Option<&Node> {
        self.nodes.get(&path.to_lowercase())
    }

    fn children(&self, dir: &str) -> Vec<Node> {
        let key = dir.to_lowercase();
        self.nodes
            .iter()
            .filter(|(k, _)| !k.is_empty() && parent(k) == key)
            .map(|(_, n)| n.clone())
            .collect()
    }
}

fn parent(path: &str) -> String {
    path.rsplit_once('\\').map_or(String::new(), |(p, _)| p.to_string())
}

/// What the server is, what it has, and what it saw.
#[derive(Debug)]
pub struct State {
    /// The dialects it speaks.
    pub dialects: Vec<u16>,
    pub require_signing: bool,
    /// Its accounts: name and password.
    pub users: Vec<(String, String)>,
    /// An unknown user is let in as a guest.
    pub guest: bool,
    pub shares: BTreeMap<String, Share>,
    /// The commands it was sent, in order, with their tree's share.
    pub log: Vec<(u16, String)>,
    /// Answer the next CREATE with STATUS_PENDING first.
    pub pend_next_create: bool,
    /// Requests that came signed.
    pub signed_requests: usize,
    /// How many connections it was given.
    pub connections: usize,
    dialect: u16,
    sessions: HashMap<u64, Session>,
    trees: HashMap<u32, String>,
    opens: HashMap<u64, Open>,
    next_session: u64,
    next_tree: u32,
    next_file: u64,
    /// The ids the answer being made gives a new session or tree.
    reply_session: Option<u64>,
    reply_tree: Option<u32>,
}

#[derive(Debug, Default)]
struct Session {
    negotiate: Vec<u8>,
    challenge: Vec<u8>,
    signer: Option<Signer>,
    user: String,
    done: bool,
}

#[derive(Debug)]
struct Open {
    tree: u32,
    path: String,
    delete: bool,
    listed: bool,
}

const SERVER_CHALLENGE: [u8; 8] = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
/// The flags of the server's CHALLENGE: 56, KEY_EXCH, 128, VERSION,
/// TARGET_INFO, EXTENDED_SESSIONSECURITY, TARGET_TYPE_SERVER,
/// ALWAYS_SIGN, NTLM, SIGN, REQUEST_TARGET, UNICODE.
const CHALLENGE_FLAGS: u32 = 0xE28A_8215;

impl State {
    pub fn new() -> State {
        State {
            dialects: proto::DIALECTS.to_vec(),
            require_signing: false,
            users: vec![("alice".into(), "Secret-1!".into())],
            guest: false,
            shares: BTreeMap::new(),
            log: Vec::new(),
            pend_next_create: false,
            signed_requests: 0,
            connections: 0,
            dialect: 0,
            sessions: HashMap::new(),
            trees: HashMap::new(),
            opens: HashMap::new(),
            next_session: 0x0000_4000_0000_0041,
            next_tree: 1,
            next_file: 1,
            reply_session: None,
            reply_tree: None,
        }
    }

    pub fn share(mut self, name: &str, share: Share) -> State {
        self.shares.insert(name.to_lowercase(), share);
        self
    }

    /// The answers to one message (an interim one first, sometimes).
    fn answer(&mut self, request: &[u8]) -> Vec<Vec<u8>> {
        let Some(header) = Header::parse(request) else { return Vec::new() };
        let session_signer = self.sessions.get(&header.session_id).and_then(|s| s.signer.clone());
        if header.flags & proto::FLAG_SIGNED != 0 {
            self.signed_requests += 1;
            if let Some(signer) = &session_signer {
                if !signer.verify(request) {
                    return vec![self.reply(&header, status::ACCESS_DENIED, error_body(), None)];
                }
            }
        } else if self.require_signing && session_signer.is_some() {
            return vec![self.reply(&header, status::ACCESS_DENIED, error_body(), None)];
        }
        let share = self.trees.get(&header.tree_id).cloned().unwrap_or_default();
        self.log.push((header.command, share));
        let mut answers = Vec::new();
        if header.command == proto::CREATE && self.pend_next_create {
            self.pend_next_create = false;
            let interim = Header { status: status::PENDING, command: header.command, credits: 1, flags: proto::FLAG_SERVER_TO_REDIR | proto::FLAG_ASYNC, message_id: header.message_id, async_id: 7, session_id: header.session_id, ..Header::default() };
            let mut message = interim.encode().to_vec();
            message.extend_from_slice(&error_body());
            answers.push(message);
        }
        let (code, body, signer) = self.handle(&header, request);
        let signer = signer.or(session_signer);
        let mut header = header;
        header.session_id = self.reply_session.take().unwrap_or(header.session_id);
        header.tree_id = self.reply_tree.take().unwrap_or(header.tree_id);
        answers.push(self.reply(&header, code, body, signer.as_ref()));
        answers
    }

    fn reply(&self, request: &Header, code: u32, body: Vec<u8>, signer: Option<&Signer>) -> Vec<u8> {
        let header = Header {
            credit_charge: request.credit_charge,
            status: code,
            command: request.command,
            credits: request.credits.max(1),
            flags: proto::FLAG_SERVER_TO_REDIR,
            message_id: request.message_id,
            tree_id: request.tree_id,
            session_id: request.session_id,
            ..Header::default()
        };
        let mut message = header.encode().to_vec();
        message.extend_from_slice(&body);
        if let Some(signer) = signer {
            // Error answers are signed too (but not STATUS_PENDING's).
            signer.sign(&mut message);
        }
        message
    }

    /// A request's status and body, and the signer of a session set up
    /// by it (its answer is the first signed).
    fn handle(&mut self, header: &Header, m: &[u8]) -> (u32, Vec<u8>, Option<Signer>) {
        let b = HEADER;
        match header.command {
            proto::NEGOTIATE => {
                let count = u16_at(m, b + 2).unwrap_or(0) as usize;
                let offered: Vec<u16> = (0..count).filter_map(|i| u16_at(m, b + 36 + 2 * i)).collect();
                let Some(&dialect) = self.dialects.iter().rev().find(|d| offered.contains(d)) else {
                    return (status::NOT_SUPPORTED, error_body(), None);
                };
                self.dialect = dialect;
                let mut r = vec![0u8; 64];
                r[0..2].copy_from_slice(&65u16.to_le_bytes());
                let mode = proto::SIGNING_ENABLED | if self.require_signing { proto::SIGNING_REQUIRED } else { 0 };
                r[2..4].copy_from_slice(&mode.to_le_bytes());
                r[4..6].copy_from_slice(&dialect.to_le_bytes());
                r[8..24].copy_from_slice(b"OTW-TEST-SERVER!");
                r[24..28].copy_from_slice(&proto::CAP_LARGE_MTU.to_le_bytes());
                for at in [28, 32, 36] {
                    r[at..at + 4].copy_from_slice(&(8u32 << 20).to_le_bytes());
                }
                r[40..48].copy_from_slice(&TIME.to_le_bytes());
                r.push(0);
                (status::SUCCESS, r, None)
            }
            proto::SESSION_SETUP => self.session_setup(header, m),
            proto::LOGOFF => {
                self.sessions.remove(&header.session_id);
                (status::SUCCESS, vec![4, 0, 0, 0], None)
            }
            proto::TREE_CONNECT => {
                if !self.sessions.get(&header.session_id).is_some_and(|s| s.done) {
                    return (status::USER_SESSION_DELETED, error_body(), None);
                }
                let offset = u16_at(m, b + 4).unwrap_or(0) as usize;
                let length = u16_at(m, b + 6).unwrap_or(0) as usize;
                let path = proto::from_utf16(m.get(offset..offset + length).unwrap_or(&[]));
                let name = path.trim_start_matches('\\').split('\\').nth(1).unwrap_or("").to_lowercase();
                if !self.shares.contains_key(&name) {
                    return (status::BAD_NETWORK_NAME, error_body(), None);
                }
                let tree = self.next_tree;
                self.next_tree += 1;
                self.trees.insert(tree, name);
                let mut r = vec![0u8; 16];
                r[0..2].copy_from_slice(&16u16.to_le_bytes());
                r[2] = proto::SHARE_DISK;
                r[12..16].copy_from_slice(&0x001f_01ffu32.to_le_bytes());
                // (The tree's id goes back in the header.)
                self.reply_tree = Some(tree);
                (status::SUCCESS, r, None)
            }
            proto::TREE_DISCONNECT => {
                self.trees.remove(&header.tree_id);
                (status::SUCCESS, vec![4, 0, 0, 0], None)
            }
            _ => self.file_command(header, m),
        }
    }

    fn session_setup(&mut self, header: &Header, m: &[u8]) -> (u32, Vec<u8>, Option<Signer>) {
        let offset = u16_at(m, HEADER + 12).unwrap_or(0) as usize;
        let length = u16_at(m, HEADER + 14).unwrap_or(0) as usize;
        let token = m.get(offset..offset + length).unwrap_or(&[]).to_vec();
        if header.session_id == 0 {
            // The NEGOTIATE message, inside the NegTokenInit.
            let Some(at) = token.windows(8).position(|w| w == ntlm::SIGNATURE) else {
                return (status::INVALID_PARAMETER, error_body(), None);
            };
            let negotiate = token[at..].to_vec();
            let challenge = challenge_message();
            let id = self.next_session;
            self.next_session += 1;
            self.sessions.insert(id, Session { negotiate, challenge: challenge.clone(), ..Session::default() });
            self.reply_session = Some(id);
            return (status::MORE_PROCESSING_REQUIRED, setup_body(0, &spnego::response_for_tests(&challenge)), None);
        }
        let Some(session) = self.sessions.get(&header.session_id) else {
            return (status::USER_SESSION_DELETED, error_body(), None);
        };
        let Some(response) = spnego::parse_response(&token) else {
            return (status::INVALID_PARAMETER, error_body(), None);
        };
        let authenticate = response.token.unwrap_or_default();
        let field = |index: usize| ntlm::field(&authenticate, 12 + 8 * index).unwrap_or(&[]).to_vec();
        let (nt, domain, user, key) = (field(1), proto::from_utf16(&field(2)), proto::from_utf16(&field(3)), field(5));
        let flags = u32_at(&authenticate, 60).unwrap_or(0);
        let password = self.users.iter().find(|(name, _)| name.eq_ignore_ascii_case(&user)).map(|(_, p)| p.clone());
        let Some(password) = password else {
            if self.guest {
                let session = self.sessions.get_mut(&header.session_id).unwrap();
                session.done = true;
                session.user = "guest".into();
                return (status::SUCCESS, setup_body(proto::SESSION_GUEST, &accept_completed(None)), None);
            }
            self.sessions.remove(&header.session_id);
            return (status::LOGON_FAILURE, error_body(), None);
        };
        // NTLMv2: the proof of the password, the session key it hides.
        let response_key = ntlm::ntowf_v2(&ntlm::nt_hash(&password), &user, &domain);
        if nt.len() < 16 || ntlm::hmac_md5(&response_key, &[&SERVER_CHALLENGE, &nt[16..]])[..] != nt[..16] {
            self.sessions.remove(&header.session_id);
            return (status::LOGON_FAILURE, error_body(), None);
        }
        let base = ntlm::hmac_md5(&response_key, &[&nt[..16]]);
        let exported: [u8; 16] = if flags & ntlm::NEGOTIATE_KEY_EXCH != 0 && key.len() == 16 { ntlm::rc4(&base, &key).try_into().unwrap() } else { base };
        let ntlm_session = ntlm::Session { flags, exported_session_key: exported };
        // The client's mechListMIC must be right.
        if response.mic.as_deref() != Some(&ntlm_session.client_signature(&spnego::mech_type_list(), 0)[..]) {
            self.sessions.remove(&header.session_id);
            return (status::LOGON_FAILURE, error_body(), None);
        }
        // (So must the MIC over the three messages.)
        let mut zeroed = authenticate.clone();
        zeroed[72..88].fill(0);
        let mic = ntlm::hmac_md5(&exported, &[&session.negotiate, &session.challenge, &zeroed]);
        if mic[..] != authenticate[72..88] {
            self.sessions.remove(&header.session_id);
            return (status::LOGON_FAILURE, error_body(), None);
        }
        let signer = Signer::new(self.dialect, &exported);
        let session = self.sessions.get_mut(&header.session_id).unwrap();
        session.done = true;
        session.user = user;
        if self.require_signing {
            session.signer = Some(signer.clone());
        }
        let server_mic = ntlm_session.server_signature(&spnego::mech_type_list(), 0);
        (status::SUCCESS, setup_body(0, &accept_completed(Some(&server_mic))), Some(signer))
    }

    fn file_command(&mut self, header: &Header, m: &[u8]) -> (u32, Vec<u8>, Option<Signer>) {
        let b = HEADER;
        let Some(share_name) = self.trees.get(&header.tree_id).cloned() else {
            return (status::NETWORK_NAME_DELETED, error_body(), None);
        };
        let file_id = |at: usize| u64_at(m, at).unwrap_or(0);
        let (code, body) = match header.command {
            proto::CREATE => {
                let access = u32_at(m, b + 24).unwrap_or(0);
                let disposition = u32_at(m, b + 36).unwrap_or(0);
                let options = u32_at(m, b + 40).unwrap_or(0);
                let attributes = u32_at(m, b + 28).unwrap_or(0);
                let offset = u16_at(m, b + 44).unwrap_or(0) as usize;
                let length = u16_at(m, b + 46).unwrap_or(0) as usize;
                let name = proto::from_utf16(m.get(offset..offset + length).unwrap_or(&[]));
                let _ = access;
                self.create(&share_name, header.tree_id, &name, disposition, options, attributes)
            }
            proto::CLOSE => {
                let id = file_id(b + 8);
                match self.opens.remove(&id) {
                    // (A file is closed on the tree it was opened on.)
                    Some(open) if open.tree != header.tree_id => {
                        self.opens.insert(id, open);
                        (status::INVALID_PARAMETER, error_body())
                    }
                    Some(open) => {
                        let share = self.shares.get_mut(&share_name).unwrap();
                        if open.delete {
                            share.nodes.remove(&open.path.to_lowercase());
                        }
                        let mut r = vec![0u8; 60];
                        r[0..2].copy_from_slice(&60u16.to_le_bytes());
                        (status::SUCCESS, r)
                    }
                    None => (status::INVALID_PARAMETER, error_body()),
                }
            }
            proto::READ => {
                let length = u32_at(m, b + 4).unwrap_or(0) as usize;
                let offset = u64_at(m, b + 8).unwrap_or(0) as usize;
                let Some(open) = self.opens.get(&file_id(b + 16)) else { return (status::INVALID_PARAMETER, error_body(), None) };
                let node = self.shares[&share_name].get(&open.path).cloned().unwrap_or_default();
                if offset >= node.data.len() {
                    (status::END_OF_FILE, error_body())
                } else {
                    let data = &node.data[offset..node.data.len().min(offset + length)];
                    let mut r = vec![0u8; 16];
                    r[0..2].copy_from_slice(&17u16.to_le_bytes());
                    r[2] = 0x50;
                    r[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
                    r.extend_from_slice(data);
                    (status::SUCCESS, r)
                }
            }
            proto::WRITE => {
                let data_offset = u16_at(m, b + 2).unwrap_or(0) as usize;
                let length = u32_at(m, b + 4).unwrap_or(0) as usize;
                let offset = u64_at(m, b + 8).unwrap_or(0) as usize;
                let Some(open) = self.opens.get(&file_id(b + 16)) else { return (status::INVALID_PARAMETER, error_body(), None) };
                let data = m.get(data_offset..data_offset + length).unwrap_or(&[]).to_vec();
                let path = open.path.to_lowercase();
                let node = self.shares.get_mut(&share_name).unwrap().nodes.get_mut(&path).unwrap();
                if node.data.len() < offset + data.len() {
                    node.data.resize(offset + data.len(), 0);
                }
                node.data[offset..offset + data.len()].copy_from_slice(&data);
                let mut r = vec![0u8; 16];
                r[0..2].copy_from_slice(&17u16.to_le_bytes());
                r[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
                (status::SUCCESS, r)
            }
            proto::QUERY_DIRECTORY => {
                let class = m[b + 2];
                let flags = m[b + 3];
                let offset = u16_at(m, b + 24).unwrap_or(0) as usize;
                let length = u16_at(m, b + 26).unwrap_or(0) as usize;
                let pattern = proto::from_utf16(m.get(offset..offset + length).unwrap_or(&[]));
                let Some(open) = self.opens.get_mut(&file_id(b + 8)) else { return (status::INVALID_PARAMETER, error_body(), None) };
                if flags & proto::RESTART_SCANS != 0 {
                    open.listed = false;
                }
                if open.listed {
                    (status::NO_MORE_FILES, error_body())
                } else {
                    open.listed = true;
                    let path = open.path.clone();
                    let share = &self.shares[&share_name];
                    let mut found: Vec<Node> = Vec::new();
                    let dot = Node { name: ".".into(), directory: true, attributes: 0x10, ..Node::default() };
                    found.push(dot.clone());
                    found.push(Node { name: "..".into(), ..dot });
                    found.extend(share.children(&path));
                    found.retain(|n| pattern == "*" || n.name.eq_ignore_ascii_case(&pattern));
                    if found.is_empty() {
                        (status::NO_SUCH_FILE, error_body())
                    } else {
                        let data = directory_listing(&found, class);
                        let mut r = vec![0u8; 8];
                        r[0..2].copy_from_slice(&9u16.to_le_bytes());
                        r[2..4].copy_from_slice(&((HEADER + 8) as u16).to_le_bytes());
                        r[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
                        r.extend_from_slice(&data);
                        (status::SUCCESS, r)
                    }
                }
            }
            proto::QUERY_INFO => {
                let (kind, class) = (m[b + 2], m[b + 3]);
                let Some(open) = self.opens.get(&file_id(b + 24)) else { return (status::INVALID_PARAMETER, error_body(), None) };
                let node = self.shares[&share_name].get(&open.path).cloned().unwrap_or_default();
                let data = match (kind, class) {
                    (proto::INFO_FILE, proto::FILE_NETWORK_OPEN_INFORMATION) => {
                        let mut d = info_bytes(&node);
                        d.extend_from_slice(&[0; 4]);
                        Some(d)
                    }
                    (proto::INFO_FILE, proto::FILE_BASIC_INFORMATION) => {
                        let mut d = [TIME; 4].iter().flat_map(|t| t.to_le_bytes()).collect::<Vec<u8>>();
                        d.extend_from_slice(&node.attributes.to_le_bytes());
                        d.extend_from_slice(&[0; 4]);
                        Some(d)
                    }
                    (proto::INFO_FILESYSTEM, proto::FS_VOLUME_INFORMATION) => {
                        let label = proto::utf16("SHARED");
                        let mut d = TIME.to_le_bytes().to_vec();
                        d.extend_from_slice(&0x1234_abcdu32.to_le_bytes());
                        d.extend_from_slice(&(label.len() as u32).to_le_bytes());
                        d.extend_from_slice(&[0, 0]);
                        d.extend_from_slice(&label);
                        Some(d)
                    }
                    (proto::INFO_FILESYSTEM, proto::FS_SIZE_INFORMATION) => {
                        let mut d = 1000u64.to_le_bytes().to_vec();
                        d.extend_from_slice(&250u64.to_le_bytes());
                        d.extend_from_slice(&8u32.to_le_bytes());
                        d.extend_from_slice(&512u32.to_le_bytes());
                        Some(d)
                    }
                    (proto::INFO_FILESYSTEM, proto::FS_ATTRIBUTE_INFORMATION) => {
                        let name = proto::utf16("NTFS");
                        let mut d = 0x00e7_00ffu32.to_le_bytes().to_vec();
                        d.extend_from_slice(&255u32.to_le_bytes());
                        d.extend_from_slice(&(name.len() as u32).to_le_bytes());
                        d.extend_from_slice(&name);
                        Some(d)
                    }
                    _ => None,
                };
                match data {
                    Some(data) => {
                        let mut r = vec![0u8; 8];
                        r[0..2].copy_from_slice(&9u16.to_le_bytes());
                        r[2..4].copy_from_slice(&((HEADER + 8) as u16).to_le_bytes());
                        r[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
                        r.extend_from_slice(&data);
                        (status::SUCCESS, r)
                    }
                    None => (status::NOT_SUPPORTED, error_body()),
                }
            }
            proto::SET_INFO => {
                let class = m[b + 3];
                let length = u32_at(m, b + 4).unwrap_or(0) as usize;
                let offset = u16_at(m, b + 8).unwrap_or(0) as usize;
                let data = m.get(offset..offset + length).unwrap_or(&[]).to_vec();
                let id = file_id(b + 16);
                let Some(open) = self.opens.get(&id) else { return (status::INVALID_PARAMETER, error_body(), None) };
                let path = open.path.clone();
                let share = self.shares.get_mut(&share_name).unwrap();
                match class {
                    proto::FILE_DISPOSITION_INFORMATION => {
                        let node = share.get(&path).cloned().unwrap_or_default();
                        if node.directory && !share.children(&path).is_empty() {
                            (status::DIRECTORY_NOT_EMPTY, error_body())
                        } else {
                            self.opens.get_mut(&id).unwrap().delete = data.first() == Some(&1);
                            (status::SUCCESS, vec![2, 0])
                        }
                    }
                    proto::FILE_RENAME_INFORMATION => {
                        let replace = data.first() == Some(&1);
                        let n = u32_at(&data, 16).unwrap_or(0) as usize;
                        let to = proto::from_utf16(data.get(20..20 + n).unwrap_or(&[]));
                        let to_key = to.to_lowercase();
                        if share.nodes.contains_key(&to_key) && !replace {
                            (status::OBJECT_NAME_COLLISION, error_body())
                        } else if !share.nodes.contains_key(&parent(&to_key)) {
                            (status::OBJECT_PATH_NOT_FOUND, error_body())
                        } else {
                            let from_key = path.to_lowercase();
                            let moved: Vec<(String, Node)> = share.nodes.iter().filter(|(k, _)| **k == from_key || k.starts_with(&format!("{from_key}\\"))).map(|(k, v)| (k.clone(), v.clone())).collect();
                            for (k, mut node) in moved {
                                share.nodes.remove(&k);
                                let new_key = format!("{to_key}{}", &k[from_key.len()..]);
                                if k == from_key {
                                    node.name = to.rsplit('\\').next().unwrap_or(&to).to_string();
                                }
                                share.nodes.insert(new_key, node);
                            }
                            self.opens.get_mut(&id).unwrap().path = to;
                            (status::SUCCESS, vec![2, 0])
                        }
                    }
                    proto::FILE_BASIC_INFORMATION => {
                        let attributes = u32_at(&data, 32).unwrap_or(0);
                        if attributes != 0 {
                            share.nodes.get_mut(&path.to_lowercase()).unwrap().attributes = attributes;
                        }
                        (status::SUCCESS, vec![2, 0])
                    }
                    proto::FILE_END_OF_FILE_INFORMATION => {
                        let size = u64_at(&data, 0).unwrap_or(0) as usize;
                        share.nodes.get_mut(&path.to_lowercase()).unwrap().data.resize(size, 0);
                        (status::SUCCESS, vec![2, 0])
                    }
                    _ => (status::NOT_SUPPORTED, error_body()),
                }
            }
            _ => (status::NOT_SUPPORTED, error_body()),
        };
        (code, body, None)
    }

    fn create(&mut self, share_name: &str, tree: u32, name: &str, disposition: u32, options: u32, attributes: u32) -> (u32, Vec<u8>) {
        let share = self.shares.get_mut(share_name).unwrap();
        let key = name.to_lowercase();
        if name.starts_with('\\') || name.contains(['*', '?', ':']) {
            return (status::OBJECT_NAME_INVALID, error_body());
        }
        let parent_key = parent(&key);
        match share.nodes.get(&parent_key) {
            Some(node) if node.directory => {}
            _ => return (status::OBJECT_PATH_NOT_FOUND, error_body()),
        }
        let exists = share.nodes.contains_key(&key);
        let want_directory = options & proto::FILE_DIRECTORY_FILE != 0;
        let action;
        match (exists, disposition) {
            (true, proto::FILE_CREATE) => return (status::OBJECT_NAME_COLLISION, error_body()),
            (false, proto::FILE_OPEN | proto::FILE_OVERWRITE) => return (status::OBJECT_NAME_NOT_FOUND, error_body()),
            (true, _) => {
                let node = share.nodes.get_mut(&key).unwrap();
                if want_directory && !node.directory {
                    return (status::NOT_A_DIRECTORY, error_body());
                }
                if options & proto::FILE_NON_DIRECTORY_FILE != 0 && node.directory {
                    return (status::FILE_IS_A_DIRECTORY, error_body());
                }
                if matches!(disposition, proto::FILE_OVERWRITE | proto::FILE_OVERWRITE_IF | proto::FILE_SUPERSEDE) {
                    node.data.clear();
                    action = 3;
                } else {
                    action = 1;
                }
            }
            (false, _) => {
                let original = name.rsplit('\\').next().unwrap_or(name).to_string();
                let attributes = if want_directory { 0x10 } else { (attributes & 0x7) | 0x20 };
                share.nodes.insert(key.clone(), Node { name: original, directory: want_directory, data: Vec::new(), attributes });
                action = 2;
            }
        }
        let node = share.nodes[&key].clone();
        let id = self.next_file;
        self.next_file += 1;
        self.opens.insert(id, Open { tree, path: name.to_string(), delete: options & proto::FILE_DELETE_ON_CLOSE != 0, listed: false });
        let mut r = vec![0u8; 88];
        r[0..2].copy_from_slice(&89u16.to_le_bytes());
        r[4..8].copy_from_slice(&(action as u32).to_le_bytes());
        r[8..60].copy_from_slice(&info_bytes(&node));
        r[64..72].copy_from_slice(&id.to_le_bytes());
        r[72..80].copy_from_slice(&id.to_le_bytes());
        (status::SUCCESS, r)
    }
}

/// The four times, the allocation, the size and the attributes (as
/// CREATE's answer and FileNetworkOpenInformation have them).
fn info_bytes(node: &Node) -> Vec<u8> {
    let mut d: Vec<u8> = [TIME; 4].iter().flat_map(|t| t.to_le_bytes()).collect();
    let size = node.data.len() as u64;
    d.extend_from_slice(&(size.div_ceil(4096) * 4096).to_le_bytes());
    d.extend_from_slice(&size.to_le_bytes());
    d.extend_from_slice(&node.attributes.to_le_bytes());
    d
}

/// The entries of a listing in `class`'s layout.
fn directory_listing(nodes: &[Node], class: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        let start = out.len();
        let name = proto::utf16(&node.name);
        let fixed = if class == proto::FILE_ID_BOTH_DIRECTORY_INFORMATION { 104 } else { 64 };
        let mut e = vec![0u8; fixed];
        for (i, t) in [TIME; 4].iter().enumerate() {
            e[8 + 8 * i..16 + 8 * i].copy_from_slice(&t.to_le_bytes());
        }
        let size = if node.directory { 0 } else { node.data.len() as u64 };
        e[40..48].copy_from_slice(&size.to_le_bytes());
        e[48..56].copy_from_slice(&(size.div_ceil(4096) * 4096).to_le_bytes());
        e[56..60].copy_from_slice(&node.attributes.to_le_bytes());
        e[60..64].copy_from_slice(&(name.len() as u32).to_le_bytes());
        if class == proto::FILE_ID_BOTH_DIRECTORY_INFORMATION && node.name.len() > 12 {
            let short = proto::utf16(&format!("{}~1", node.name[..6].to_uppercase()));
            e[68] = short.len() as u8;
            e[70..70 + short.len()].copy_from_slice(&short);
        }
        e.extend_from_slice(&name);
        while e.len() % 8 != 0 && index + 1 < nodes.len() {
            e.push(0);
        }
        let next = if index + 1 < nodes.len() { e.len() as u32 } else { 0 };
        e[0..4].copy_from_slice(&next.to_le_bytes());
        out.extend_from_slice(&e);
        let _ = start;
    }
    out
}

fn error_body() -> Vec<u8> {
    vec![9, 0, 0, 0, 0, 0, 0, 0, 0]
}

fn setup_body(flags: u16, token: &[u8]) -> Vec<u8> {
    let mut r = vec![0u8; 8];
    r[0..2].copy_from_slice(&9u16.to_le_bytes());
    r[2..4].copy_from_slice(&flags.to_le_bytes());
    r[4..6].copy_from_slice(&((HEADER + 8) as u16).to_le_bytes());
    r[6..8].copy_from_slice(&(token.len() as u16).to_le_bytes());
    r.extend_from_slice(token);
    r
}

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = content.len();
    if n < 0x80 {
        out.push(n as u8);
    } else {
        out.extend_from_slice(&[0x82, (n >> 8) as u8, n as u8]);
    }
    out.extend_from_slice(content);
    out
}

/// The final NegTokenResp: accept-completed, with the server's
/// mechListMIC.
fn accept_completed(mic: Option<&[u8]>) -> Vec<u8> {
    let mut fields = der(0xa0, &der(0x0a, &[spnego::ACCEPT_COMPLETED]));
    if let Some(mic) = mic {
        fields.extend(der(0xa3, &der(0x04, mic)));
    }
    der(0xa1, &der(0x30, &fields))
}

/// The server's CHALLENGE: its nonce and target information (names and
/// a timestamp).
pub fn challenge_message() -> Vec<u8> {
    let target = proto::utf16("SERVER");
    let mut info = Vec::new();
    for (id, value) in [(2u16, proto::utf16("SERVER")), (1, proto::utf16("SERVER")), (3, proto::utf16("server")), (7, TIME.to_le_bytes().to_vec())] {
        info.extend_from_slice(&id.to_le_bytes());
        info.extend_from_slice(&(value.len() as u16).to_le_bytes());
        info.extend_from_slice(&value);
    }
    info.extend_from_slice(&[0; 4]);
    let mut m = ntlm::SIGNATURE.to_vec();
    m.extend_from_slice(&2u32.to_le_bytes());
    m.extend_from_slice(&(target.len() as u16).to_le_bytes());
    m.extend_from_slice(&(target.len() as u16).to_le_bytes());
    m.extend_from_slice(&56u32.to_le_bytes());
    m.extend_from_slice(&CHALLENGE_FLAGS.to_le_bytes());
    m.extend_from_slice(&SERVER_CHALLENGE);
    m.extend_from_slice(&[0; 8]);
    m.extend_from_slice(&(info.len() as u16).to_le_bytes());
    m.extend_from_slice(&(info.len() as u16).to_le_bytes());
    m.extend_from_slice(&((56 + target.len()) as u32).to_le_bytes());
    m.extend_from_slice(&ntlm::VERSION);
    m.extend_from_slice(&target);
    m.extend_from_slice(&info);
    m
}

/// A connection to the server: what the client sends is answered at
/// once, and the answers wait to be received.
pub struct Connection {
    pub state: Arc<Mutex<State>>,
    incoming: Vec<u8>,
    outgoing: VecDeque<u8>,
}

impl Connection {
    pub fn new(state: Arc<Mutex<State>>) -> Connection {
        state.lock().unwrap().connections += 1;
        Connection { state, incoming: Vec::new(), outgoing: VecDeque::new() }
    }
}

impl Wire for Connection {
    fn send(&mut self, data: &[u8]) -> Result<(), u32> {
        self.incoming.extend_from_slice(data);
        while let Some(length) = proto::framed_length(&self.incoming) {
            if self.incoming.len() < 4 + length {
                break;
            }
            let request: Vec<u8> = self.incoming.drain(..4 + length).skip(4).collect();
            let answers = self.state.lock().unwrap().answer(&request);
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
