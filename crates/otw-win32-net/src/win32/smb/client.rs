//! An SMB2 client connection ([MS-SMB2] 3.2): the dialect negotiated,
//! a session set up with NTLM in SPNEGO (`inet::ntlm`, `inet::spnego`:
//! the same messages WinHTTP sends), and the requests on a share that
//! OTW's redirector makes, one at a time.
//!
//! Requests go one after another over the connection, so the credits a
//! server grants never run out: each request asks for some, and charges
//! one (64 KiB at most a READ or WRITE; none under 2.0.2, which has no
//! CreditCharge). An interim STATUS_PENDING answer is passed over and
//! the final one waited for. Once a session is set up its requests are
//! signed when the server requires signing, and its answers checked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::proto::{self, status, Create, DirEntry, Header, Negotiated, Opened, HEADER};
use super::signing::Signer;
use crate::win32::inet::{ntlm, spnego, Wire};

/// Why a request failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The server's NTSTATUS.
    Status(u32),
    /// The connection failed (a WinINet error code, `inet::errors`).
    Wire(u32),
    /// The server's answer made no sense, or was not signed as it had to
    /// be.
    Protocol,
}

pub type Result<T> = core::result::Result<T, Error>;

/// The most a READ or WRITE moves (one credit's worth).
pub const CHUNK: u32 = 65536;
/// The credits each request asks for (as many as a 4 MiB transfer
/// takes).
const CREDIT_REQUEST: u16 = 64;
/// The largest message taken from a server.
const MESSAGE_LIMIT: usize = 16 << 20;

/// A connection to a server.
pub struct Client<W: Wire> {
    wire: W,
    received: Vec<u8>,
    next_id: u64,
    pub negotiated: Negotiated,
    pub session_id: u64,
    /// SESSION_SETUP's flags: a guest's or an anonymous session.
    pub session_flags: u16,
    signer: Option<Signer>,
    /// The session key (NTLM's exported session key), once set up.
    pub session_key: Option<[u8; 16]>,
}

/// Who logs on: a user's NTLM identity and the random numbers and names
/// of the exchange (`ntlm::Context`; its target name `cifs/server`).
#[derive(Clone, Debug)]
pub struct Logon {
    pub identity: ntlm::Identity,
    pub context: ntlm::Context,
}

impl<W: Wire> Client<W> {
    /// Negotiate a dialect over `wire` (a new connection), offering
    /// `dialects`.
    pub fn negotiate(wire: W, dialects: &[u16], client_guid: &[u8; 16]) -> Result<Client<W>> {
        let mut client = Client { wire, received: Vec::new(), next_id: 0, negotiated: Negotiated::default(), session_id: 0, session_flags: 0, signer: None, session_key: None };
        let (header, message) = client.exchange(proto::NEGOTIATE, 0, proto::negotiate(dialects, client_guid), 0)?;
        if header.status != status::SUCCESS {
            return Err(Error::Status(header.status));
        }
        client.negotiated = Negotiated::parse(&message).ok_or(Error::Protocol)?;
        if !dialects.contains(&client.negotiated.dialect) {
            return Err(Error::Protocol);
        }
        Ok(client)
    }

    /// Number the next request `id` (a test replaying an exchange some
    /// of whose requests it leaves out).
    #[cfg(test)]
    pub fn skip_to(&mut self, id: u64) {
        self.next_id = id;
    }

    /// The dialect the server chose.
    pub fn dialect(&self) -> u16 {
        self.negotiated.dialect
    }

    /// Whether the server requires its messages signed.
    pub fn signing_required(&self) -> bool {
        self.negotiated.security_mode & proto::SIGNING_REQUIRED != 0
    }

    /// Whether this session's messages are signed.
    pub fn signing(&self) -> bool {
        self.signer.is_some()
    }

    /// Set up a session for `logon` ([MS-SMB2] 3.2.5.3): NTLM's NEGOTIATE
    /// in a NegTokenInit, its AUTHENTICATE and the mechListMIC in a
    /// NegTokenResp. The session key signs what follows when the server
    /// requires it (a guest's or an anonymous session signs nothing).
    pub fn session_setup(&mut self, logon: &Logon) -> Result<()> {
        let negotiate = ntlm::negotiate();
        let (header, message) = self.exchange(proto::SESSION_SETUP, 0, proto::session_setup(&spnego::init_token(&negotiate)), self.charge(0))?;
        if header.status != status::MORE_PROCESSING_REQUIRED {
            return Err(Error::Status(if header.status == status::SUCCESS { status::LOGON_FAILURE } else { header.status }));
        }
        self.session_id = header.session_id;
        let (_, token) = proto::session_setup_response(&message).ok_or(Error::Protocol)?;
        // The CHALLENGE in the server's NegTokenResp (or bare).
        let challenge = match spnego::parse_response(&token) {
            Some(response) => response.token.ok_or(Error::Protocol)?,
            None => token,
        };
        let (authenticate, session) = ntlm::authenticate_keyed(&negotiate, &challenge, &logon.identity, &logon.context).ok_or(Error::Protocol)?;
        let mic = session.client_signature(&spnego::mech_type_list(), 0);
        let (header, message) = self.exchange(proto::SESSION_SETUP, 0, proto::session_setup(&spnego::response_token(&authenticate, &mic)), self.charge(0))?;
        if header.status != status::SUCCESS {
            self.session_id = 0;
            return Err(Error::Status(header.status));
        }
        let (flags, _) = proto::session_setup_response(&message).ok_or(Error::Protocol)?;
        self.session_flags = flags;
        let key = session.exported_session_key;
        self.session_key = Some(key);
        if flags & (proto::SESSION_GUEST | proto::SESSION_NULL) == 0 {
            let signer = Signer::new(self.dialect(), &key);
            // The server signs its last answer with the session's key.
            if header.flags & proto::FLAG_SIGNED != 0 && !signer.verify(&message) {
                self.session_id = 0;
                return Err(Error::Protocol);
            }
            if self.signing_required() {
                self.signer = Some(signer);
            }
        } else if self.signing_required() && flags & proto::SESSION_GUEST != 0 {
            // A guest session cannot sign: a server that requires
            // signing is not used as a guest ([MS-SMB2] 3.2.5.3.1).
            return Err(Error::Status(status::ACCESS_DENIED));
        }
        Ok(())
    }

    /// TREE_CONNECT to `\\server\share`: the tree's id and share type.
    pub fn tree_connect(&mut self, path: &str) -> Result<(u32, u8)> {
        let (header, message) = self.exchange(proto::TREE_CONNECT, 0, proto::tree_connect(path), self.charge(0))?;
        check(&header)?;
        let (share_type, _, _) = proto::tree_connect_response(&message).ok_or(Error::Protocol)?;
        Ok((header.tree_id, share_type))
    }

    pub fn tree_disconnect(&mut self, tree: u32) -> Result<()> {
        let (header, _) = self.exchange(proto::TREE_DISCONNECT, tree, proto::empty_request(), self.charge(0))?;
        check(&header)
    }

    pub fn logoff(&mut self) -> Result<()> {
        let (header, _) = self.exchange(proto::LOGOFF, 0, proto::empty_request(), self.charge(0))?;
        self.signer = None;
        self.session_id = 0;
        check(&header)
    }

    /// CREATE of `name` on `tree`.
    pub fn create(&mut self, tree: u32, name: &str, create: &Create) -> Result<Opened> {
        let (header, message) = self.exchange(proto::CREATE, tree, proto::create(name, create), self.charge(0))?;
        check(&header)?;
        proto::create_response(&message).ok_or(Error::Protocol)
    }

    pub fn close(&mut self, tree: u32, file: &[u8; 16]) -> Result<()> {
        let (header, _) = self.exchange(proto::CLOSE, tree, proto::close(file), self.charge(0))?;
        check(&header)
    }

    /// READ of up to `length` bytes at `offset` (at most [`CHUNK`]);
    /// nothing at the end of the file.
    pub fn read(&mut self, tree: u32, file: &[u8; 16], offset: u64, length: u32) -> Result<Vec<u8>> {
        let length = length.min(CHUNK).min(self.negotiated.max_read.max(1));
        let (header, message) = self.exchange(proto::READ, tree, proto::read(file, offset, length), self.charge(length))?;
        if header.status == status::END_OF_FILE {
            return Ok(Vec::new());
        }
        check(&header)?;
        proto::read_response(&message).map(<[u8]>::to_vec).ok_or(Error::Protocol)
    }

    /// The whole file, from its start.
    pub fn read_all(&mut self, tree: u32, file: &[u8; 16]) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        loop {
            let chunk = self.read(tree, file, data.len() as u64, CHUNK)?;
            if chunk.is_empty() {
                return Ok(data);
            }
            data.extend_from_slice(&chunk);
        }
    }

    /// WRITE of `data` at `offset`, in chunks.
    pub fn write(&mut self, tree: u32, file: &[u8; 16], offset: u64, data: &[u8]) -> Result<()> {
        let chunk = (CHUNK.min(self.negotiated.max_write.max(1))) as usize;
        let mut done = 0usize;
        while done < data.len() {
            let part = &data[done..data.len().min(done + chunk)];
            let (header, message) = self.exchange(proto::WRITE, tree, proto::write(file, offset + done as u64, part), self.charge(part.len() as u32))?;
            check(&header)?;
            let count = proto::write_response(&message).ok_or(Error::Protocol)? as usize;
            if count == 0 {
                return Err(Error::Protocol);
            }
            done += count.min(part.len());
        }
        Ok(())
    }

    /// The entries of the directory open as `file` that match `pattern`,
    /// all of them (QUERY_DIRECTORY until STATUS_NO_MORE_FILES), `.` and
    /// `..` among them as the server lists them.
    pub fn list(&mut self, tree: u32, file: &[u8; 16], pattern: &str) -> Result<Vec<DirEntry>> {
        let class = proto::FILE_ID_BOTH_DIRECTORY_INFORMATION;
        let mut entries = Vec::new();
        let mut flags = proto::RESTART_SCANS;
        while let Some(more) = self.query_directory(tree, file, class, flags, pattern)? {
            if more.is_empty() {
                break;
            }
            entries.extend(more);
            flags = 0;
        }
        Ok(entries)
    }

    /// One QUERY_DIRECTORY: the entries it gave, None once there are no
    /// more (or none matched).
    pub fn query_directory(&mut self, tree: u32, file: &[u8; 16], class: u8, flags: u8, pattern: &str) -> Result<Option<Vec<DirEntry>>> {
        let (header, message) = self.exchange(proto::QUERY_DIRECTORY, tree, proto::query_directory(file, class, flags, pattern, CHUNK), self.charge(CHUNK))?;
        match header.status {
            status::NO_MORE_FILES | status::NO_SUCH_FILE => return Ok(None),
            _ => check(&header)?,
        }
        let output = proto::output_buffer(&message).ok_or(Error::Protocol)?;
        if output.is_empty() {
            return Ok(Some(Vec::new()));
        }
        proto::directory_entries(output, class).map(Some).ok_or(Error::Protocol)
    }

    /// QUERY_INFO of a class of the file's (`proto::INFO_FILE`) or its
    /// volume's (`proto::INFO_FILESYSTEM`).
    pub fn query_info(&mut self, tree: u32, file: &[u8; 16], kind: u8, class: u8) -> Result<Vec<u8>> {
        let (header, message) = self.exchange(proto::QUERY_INFO, tree, proto::query_info(file, kind, class, 4096), self.charge(0))?;
        check(&header)?;
        proto::output_buffer(&message).map(<[u8]>::to_vec).ok_or(Error::Protocol)
    }

    /// SET_INFO of a class of the file's.
    pub fn set_info(&mut self, tree: u32, file: &[u8; 16], class: u8, data: &[u8]) -> Result<()> {
        let (header, _) = self.exchange(proto::SET_INFO, tree, proto::set_info(file, proto::INFO_FILE, class, data), self.charge(0))?;
        check(&header)
    }

    /// The CreditCharge of a request moving `bytes`: none under 2.0.2,
    /// else one for every 64 KiB begun (one at least).
    fn charge(&self, bytes: u32) -> u16 {
        if self.dialect() <= proto::SMB_202 {
            0
        } else {
            bytes.saturating_sub(1).div_euclid(65536) as u16 + 1
        }
    }

    /// Send a request and wait for its answer: the answer's header and
    /// the whole message.
    fn exchange(&mut self, command: u16, tree: u32, body: Vec<u8>, charge: u16) -> Result<(Header, Vec<u8>)> {
        let message_id = self.next_id;
        self.next_id += u64::from(charge.max(1));
        let header = Header {
            credit_charge: charge,
            command,
            credits: CREDIT_REQUEST,
            message_id,
            tree_id: tree,
            session_id: self.session_id,
            ..Header::default()
        };
        let mut message = header.encode().to_vec();
        message.extend_from_slice(&body);
        if let Some(signer) = &self.signer {
            signer.sign(&mut message);
        }
        self.wire.send(&proto::frame(&message)).map_err(Error::Wire)?;
        loop {
            let answer = self.receive()?;
            let header = Header::parse(&answer).ok_or(Error::Protocol)?;
            if header.flags & proto::FLAG_SERVER_TO_REDIR == 0 || header.message_id != message_id {
                // (An oplock break, say: no request of OTW's asks for one.)
                if header.message_id == u64::MAX {
                    continue;
                }
                return Err(Error::Protocol);
            }
            // An interim answer: the final one comes later.
            if header.status == status::PENDING && header.flags & proto::FLAG_ASYNC != 0 {
                continue;
            }
            if let Some(signer) = &self.signer {
                if header.flags & proto::FLAG_SIGNED == 0 || !signer.verify(&answer) {
                    return Err(Error::Protocol);
                }
            }
            return Ok((header, answer));
        }
    }

    /// The next message from the server, its framing taken off.
    fn receive(&mut self) -> Result<Vec<u8>> {
        loop {
            if let Some(length) = proto::framed_length(&self.received) {
                if length > MESSAGE_LIMIT || length < HEADER {
                    return Err(Error::Protocol);
                }
                if self.received.len() >= 4 + length {
                    let message = self.received[4..4 + length].to_vec();
                    self.received.drain(..4 + length);
                    return Ok(message);
                }
            }
            let mut buffer = vec![0u8; 65536 + 512];
            let count = self.wire.receive(&mut buffer).map_err(Error::Wire)?;
            if count == 0 {
                return Err(Error::Wire(crate::win32::inet::errors::CONNECTION_ABORTED));
            }
            self.received.extend_from_slice(&buffer[..count]);
        }
    }
}

/// A non-success status as an error.
fn check(header: &Header) -> Result<()> {
    if header.status == status::SUCCESS {
        Ok(())
    } else {
        Err(Error::Status(header.status))
    }
}
