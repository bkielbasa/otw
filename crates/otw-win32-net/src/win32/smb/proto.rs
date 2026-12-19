//! SMB2's messages ([MS-SMB2] section 2.2): the 64-byte header, the
//! requests a client sends and the parts of the responses it reads, and
//! the Direct TCP framing (a zero byte and a 24-bit big-endian length
//! before each message, [MS-SMB2] 2.1).
//!
//! Integers are little-endian; offsets in a message count from the start
//! of its header.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// The header's size, and where a message's body starts.
pub const HEADER: usize = 64;
pub const PROTOCOL_ID: [u8; 4] = [0xfe, b'S', b'M', b'B'];

/// SMB2_* commands.
pub const NEGOTIATE: u16 = 0x00;
pub const SESSION_SETUP: u16 = 0x01;
pub const LOGOFF: u16 = 0x02;
pub const TREE_CONNECT: u16 = 0x03;
pub const TREE_DISCONNECT: u16 = 0x04;
pub const CREATE: u16 = 0x05;
pub const CLOSE: u16 = 0x06;
pub const FLUSH: u16 = 0x07;
pub const READ: u16 = 0x08;
pub const WRITE: u16 = 0x09;
pub const QUERY_DIRECTORY: u16 = 0x0e;
pub const QUERY_INFO: u16 = 0x10;
pub const SET_INFO: u16 = 0x11;

/// SMB2_FLAGS_*.
pub const FLAG_SERVER_TO_REDIR: u32 = 0x0000_0001;
pub const FLAG_ASYNC: u32 = 0x0000_0002;
pub const FLAG_SIGNED: u32 = 0x0000_0008;

/// Dialects.
pub const SMB_202: u16 = 0x0202;
pub const SMB_210: u16 = 0x0210;
pub const SMB_300: u16 = 0x0300;
pub const SMB_302: u16 = 0x0302;
/// What OTW offers: 2.0.2 to 3.0.2 (3.1.1's negotiate contexts and
/// pre-authentication integrity are not done).
pub const DIALECTS: [u16; 4] = [SMB_202, SMB_210, SMB_300, SMB_302];

/// SMB2_NEGOTIATE_SIGNING_ENABLED and _REQUIRED.
pub const SIGNING_ENABLED: u16 = 0x1;
pub const SIGNING_REQUIRED: u16 = 0x2;

/// SMB2_GLOBAL_CAP_LARGE_MTU: multi-credit requests.
pub const CAP_LARGE_MTU: u32 = 0x4;

/// SMB2_SESSION_FLAG_IS_GUEST, _IS_NULL.
pub const SESSION_GUEST: u16 = 0x1;
pub const SESSION_NULL: u16 = 0x2;

/// SMB2_SHARE_TYPE_*.
pub const SHARE_DISK: u8 = 1;
pub const SHARE_PIPE: u8 = 2;
pub const SHARE_PRINT: u8 = 3;

/// The NTSTATUS values a client tells apart.
pub mod status {
    pub const SUCCESS: u32 = 0;
    pub const PENDING: u32 = 0x0000_0103;
    pub const BUFFER_OVERFLOW: u32 = 0x8000_0005;
    pub const NO_MORE_FILES: u32 = 0x8000_0006;
    pub const INVALID_PARAMETER: u32 = 0xC000_000D;
    pub const NO_SUCH_FILE: u32 = 0xC000_000F;
    pub const END_OF_FILE: u32 = 0xC000_0011;
    pub const MORE_PROCESSING_REQUIRED: u32 = 0xC000_0016;
    pub const ACCESS_DENIED: u32 = 0xC000_0022;
    pub const OBJECT_NAME_INVALID: u32 = 0xC000_0033;
    pub const OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
    pub const OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
    pub const OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
    pub const SHARING_VIOLATION: u32 = 0xC000_0043;
    pub const DELETE_PENDING: u32 = 0xC000_0056;
    pub const LOGON_FAILURE: u32 = 0xC000_006D;
    pub const ACCOUNT_RESTRICTION: u32 = 0xC000_006E;
    pub const PASSWORD_EXPIRED: u32 = 0xC000_0071;
    pub const ACCOUNT_DISABLED: u32 = 0xC000_0072;
    pub const DISK_FULL: u32 = 0xC000_007F;
    pub const MEDIA_WRITE_PROTECTED: u32 = 0xC000_00A2;
    pub const FILE_IS_A_DIRECTORY: u32 = 0xC000_00BA;
    pub const NOT_SUPPORTED: u32 = 0xC000_00BB;
    pub const BAD_NETWORK_PATH: u32 = 0xC000_00BE;
    pub const NETWORK_NAME_DELETED: u32 = 0xC000_00C9;
    pub const BAD_NETWORK_NAME: u32 = 0xC000_00CC;
    pub const DIRECTORY_NOT_EMPTY: u32 = 0xC000_0101;
    pub const NOT_A_DIRECTORY: u32 = 0xC000_0103;
    pub const CANNOT_DELETE: u32 = 0xC000_0121;
    pub const USER_SESSION_DELETED: u32 = 0xC000_0203;
}

/// FILE_* create dispositions.
pub const FILE_SUPERSEDE: u32 = 0;
pub const FILE_OPEN: u32 = 1;
pub const FILE_CREATE: u32 = 2;
pub const FILE_OPEN_IF: u32 = 3;
pub const FILE_OVERWRITE: u32 = 4;
pub const FILE_OVERWRITE_IF: u32 = 5;

/// FILE_* create options.
pub const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
pub const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
pub const FILE_DELETE_ON_CLOSE: u32 = 0x0000_1000;

/// Access rights.
pub const FILE_READ_DATA: u32 = 0x0000_0001;
pub const FILE_WRITE_DATA: u32 = 0x0000_0002;
pub const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
pub const FILE_WRITE_ATTRIBUTES: u32 = 0x0000_0100;
pub const DELETE: u32 = 0x0001_0000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;

/// FILE_SHARE_READ | _WRITE | _DELETE.
pub const SHARE_ALL: u32 = 0x7;

/// SMB2_0_INFO_FILE and _FILESYSTEM.
pub const INFO_FILE: u8 = 1;
pub const INFO_FILESYSTEM: u8 = 2;

/// File information classes.
pub const FILE_DIRECTORY_INFORMATION: u8 = 0x01;
pub const FILE_BASIC_INFORMATION: u8 = 0x04;
pub const FILE_STANDARD_INFORMATION: u8 = 0x05;
pub const FILE_RENAME_INFORMATION: u8 = 0x0a;
pub const FILE_DISPOSITION_INFORMATION: u8 = 0x0d;
pub const FILE_END_OF_FILE_INFORMATION: u8 = 0x14;
pub const FILE_NETWORK_OPEN_INFORMATION: u8 = 0x22;
pub const FILE_ID_BOTH_DIRECTORY_INFORMATION: u8 = 0x25;

/// File system information classes.
pub const FS_VOLUME_INFORMATION: u8 = 0x01;
pub const FS_SIZE_INFORMATION: u8 = 0x03;
pub const FS_ATTRIBUTE_INFORMATION: u8 = 0x05;

/// SMB2_RESTART_SCANS.
pub const RESTART_SCANS: u8 = 0x01;

pub fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

pub fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

pub fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

pub fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

pub fn from_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// A message's header ([MS-SMB2] 2.2.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub credit_charge: u16,
    /// The status of a response (a request's ChannelSequence: 0).
    pub status: u32,
    pub command: u16,
    /// CreditRequest, CreditResponse.
    pub credits: u16,
    pub flags: u32,
    pub next_command: u32,
    pub message_id: u64,
    /// The async id of an ASYNC response, else 0.
    pub async_id: u64,
    pub tree_id: u32,
    pub session_id: u64,
    pub signature: [u8; 16],
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER] {
        let mut h = [0u8; HEADER];
        h[0..4].copy_from_slice(&PROTOCOL_ID);
        h[4..6].copy_from_slice(&64u16.to_le_bytes());
        h[6..8].copy_from_slice(&self.credit_charge.to_le_bytes());
        h[8..12].copy_from_slice(&self.status.to_le_bytes());
        h[12..14].copy_from_slice(&self.command.to_le_bytes());
        h[14..16].copy_from_slice(&self.credits.to_le_bytes());
        h[16..20].copy_from_slice(&self.flags.to_le_bytes());
        h[20..24].copy_from_slice(&self.next_command.to_le_bytes());
        h[24..32].copy_from_slice(&self.message_id.to_le_bytes());
        if self.flags & FLAG_ASYNC != 0 {
            h[32..40].copy_from_slice(&self.async_id.to_le_bytes());
        } else {
            // Reserved: the ProcessId 0xFEFF of SMB's, as Windows' and
            // other clients send it (measured: Windows answers either).
            h[32..36].copy_from_slice(&0xFEFFu32.to_le_bytes());
            h[36..40].copy_from_slice(&self.tree_id.to_le_bytes());
        }
        h[40..48].copy_from_slice(&self.session_id.to_le_bytes());
        h[48..64].copy_from_slice(&self.signature);
        h
    }

    pub fn parse(message: &[u8]) -> Option<Header> {
        if message.get(0..4)? != PROTOCOL_ID || u16_at(message, 4)? != 64 {
            return None;
        }
        let flags = u32_at(message, 16)?;
        let asynchronous = flags & FLAG_ASYNC != 0;
        Some(Header {
            credit_charge: u16_at(message, 6)?,
            status: u32_at(message, 8)?,
            command: u16_at(message, 12)?,
            credits: u16_at(message, 14)?,
            flags,
            next_command: u32_at(message, 20)?,
            message_id: u64_at(message, 24)?,
            async_id: if asynchronous { u64_at(message, 32)? } else { 0 },
            tree_id: if asynchronous { 0 } else { u32_at(message, 36)? },
            session_id: u64_at(message, 40)?,
            signature: message.get(48..64)?.try_into().ok()?,
        })
    }
}

/// A message with its Direct TCP framing.
pub fn frame(message: &[u8]) -> Vec<u8> {
    let n = message.len() as u32;
    let mut out = Vec::with_capacity(message.len() + 4);
    out.extend_from_slice(&[0, (n >> 16) as u8, (n >> 8) as u8, n as u8]);
    out.extend_from_slice(message);
    out
}

/// The length of the framed message at the start of `data`, once its
/// four framing bytes are there.
pub fn framed_length(data: &[u8]) -> Option<usize> {
    let b = data.get(..4)?;
    Some((b[1] as usize) << 16 | (b[2] as usize) << 8 | b[3] as usize)
}

/// A body's fixed part with its variable buffer appended at the offset
/// the fixed part's size puts it (`HEADER + fixed.len()`): the buffer is
/// at least one byte, as [MS-SMB2] wants of a body whose StructureSize
/// counts one.
fn with_buffer(mut fixed: Vec<u8>, buffer: &[u8]) -> Vec<u8> {
    if buffer.is_empty() {
        fixed.push(0);
    } else {
        fixed.extend_from_slice(buffer);
    }
    fixed
}

/// NEGOTIATE ([MS-SMB2] 2.2.3): the dialects, SIGNING_ENABLED, no
/// capabilities, the client's GUID.
pub fn negotiate(dialects: &[u16], client_guid: &[u8; 16]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&36u16.to_le_bytes());
    b.extend_from_slice(&(dialects.len() as u16).to_le_bytes());
    b.extend_from_slice(&SIGNING_ENABLED.to_le_bytes());
    b.extend_from_slice(&[0; 2]);
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(client_guid);
    b.extend_from_slice(&[0; 8]);
    for dialect in dialects {
        b.extend_from_slice(&dialect.to_le_bytes());
    }
    b
}

/// What a NEGOTIATE response says ([MS-SMB2] 2.2.4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Negotiated {
    pub security_mode: u16,
    pub dialect: u16,
    pub server_guid: [u8; 16],
    pub capabilities: u32,
    pub max_transact: u32,
    pub max_read: u32,
    pub max_write: u32,
    pub system_time: u64,
    /// The server's GSS token (SPNEGO's NegTokenInit2), often unused.
    pub security_buffer: Vec<u8>,
}

impl Negotiated {
    pub fn parse(message: &[u8]) -> Option<Negotiated> {
        let b = HEADER;
        if u16_at(message, b)? != 65 {
            return None;
        }
        let offset = u16_at(message, b + 56)? as usize;
        let length = u16_at(message, b + 58)? as usize;
        let security_buffer = if length == 0 { Vec::new() } else { message.get(offset..offset + length)?.to_vec() };
        Some(Negotiated {
            security_mode: u16_at(message, b + 2)?,
            dialect: u16_at(message, b + 4)?,
            server_guid: message.get(b + 8..b + 24)?.try_into().ok()?,
            capabilities: u32_at(message, b + 24)?,
            max_transact: u32_at(message, b + 28)?,
            max_read: u32_at(message, b + 32)?,
            max_write: u32_at(message, b + 36)?,
            system_time: u64_at(message, b + 40)?,
            security_buffer,
        })
    }
}

/// SESSION_SETUP ([MS-SMB2] 2.2.5) carrying a GSS token.
pub fn session_setup(token: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&25u16.to_le_bytes());
    b.push(0); // Flags
    b.push(SIGNING_ENABLED as u8);
    b.extend_from_slice(&0u32.to_le_bytes()); // Capabilities
    b.extend_from_slice(&0u32.to_le_bytes()); // Channel
    b.extend_from_slice(&((HEADER + 24) as u16).to_le_bytes());
    b.extend_from_slice(&(token.len() as u16).to_le_bytes());
    b.extend_from_slice(&0u64.to_le_bytes()); // PreviousSessionId
    with_buffer(b, token)
}

/// A SESSION_SETUP response's SessionFlags and GSS token ([MS-SMB2]
/// 2.2.6).
pub fn session_setup_response(message: &[u8]) -> Option<(u16, Vec<u8>)> {
    let b = HEADER;
    let flags = u16_at(message, b + 2)?;
    let offset = u16_at(message, b + 4)? as usize;
    let length = u16_at(message, b + 6)? as usize;
    let token = if length == 0 { Vec::new() } else { message.get(offset..offset + length)?.to_vec() };
    Some((flags, token))
}

/// LOGOFF and TREE_DISCONNECT: StructureSize 4, nothing else.
pub fn empty_request() -> Vec<u8> {
    vec![4, 0, 0, 0]
}

/// TREE_CONNECT ([MS-SMB2] 2.2.9) to `path`, `\\server\share`.
pub fn tree_connect(path: &str) -> Vec<u8> {
    let name = utf16(path);
    let mut b = Vec::new();
    b.extend_from_slice(&9u16.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&((HEADER + 8) as u16).to_le_bytes());
    b.extend_from_slice(&(name.len() as u16).to_le_bytes());
    with_buffer(b, &name)
}

/// A TREE_CONNECT response: (ShareType, ShareFlags, MaximalAccess)
/// ([MS-SMB2] 2.2.10).
pub fn tree_connect_response(message: &[u8]) -> Option<(u8, u32, u32)> {
    let b = HEADER;
    Some((*message.get(b + 2)?, u32_at(message, b + 4)?, u32_at(message, b + 12)?))
}

/// A CREATE request's parameters ([MS-SMB2] 2.2.13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Create {
    pub access: u32,
    pub attributes: u32,
    pub share: u32,
    pub disposition: u32,
    pub options: u32,
}

/// CREATE of `name` (relative to the share's root, `\`-separated, no
/// leading `\`; empty for the root).
pub fn create(name: &str, create: &Create) -> Vec<u8> {
    let name = utf16(name);
    let mut b = Vec::new();
    b.extend_from_slice(&57u16.to_le_bytes());
    b.push(0); // SecurityFlags
    b.push(0); // RequestedOplockLevel: none
    b.extend_from_slice(&2u32.to_le_bytes()); // ImpersonationLevel: Impersonation
    b.extend_from_slice(&[0; 16]); // SmbCreateFlags, Reserved
    b.extend_from_slice(&create.access.to_le_bytes());
    b.extend_from_slice(&create.attributes.to_le_bytes());
    b.extend_from_slice(&create.share.to_le_bytes());
    b.extend_from_slice(&create.disposition.to_le_bytes());
    b.extend_from_slice(&create.options.to_le_bytes());
    b.extend_from_slice(&((HEADER + 56) as u16).to_le_bytes());
    b.extend_from_slice(&(name.len() as u16).to_le_bytes());
    b.extend_from_slice(&[0; 8]); // CreateContextsOffset, Length
    with_buffer(b, &name)
}

/// A file's times (FILETIMEs), sizes and attributes, as CREATE's
/// response, CLOSE's, FileNetworkOpenInformation and the directory
/// listings carry them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileInfo {
    pub created: u64,
    pub accessed: u64,
    pub written: u64,
    pub changed: u64,
    pub allocation: u64,
    pub size: u64,
    pub attributes: u32,
}

/// FILE_ATTRIBUTE_DIRECTORY.
pub const ATTRIBUTE_DIRECTORY: u32 = 0x10;

impl FileInfo {
    pub fn directory(&self) -> bool {
        self.attributes & ATTRIBUTE_DIRECTORY != 0
    }

    /// The four times, the two sizes and the attributes at `at`.
    fn parse(data: &[u8], at: usize) -> Option<FileInfo> {
        Some(FileInfo {
            created: u64_at(data, at)?,
            accessed: u64_at(data, at + 8)?,
            written: u64_at(data, at + 16)?,
            changed: u64_at(data, at + 24)?,
            allocation: u64_at(data, at + 32)?,
            size: u64_at(data, at + 40)?,
            attributes: u32_at(data, at + 48)?,
        })
    }

    /// FileNetworkOpenInformation ([MS-FSCC] 2.4.29).
    pub fn network_open(data: &[u8]) -> Option<FileInfo> {
        FileInfo::parse(data, 0)
    }
}

/// An open file: its FileId and what CREATE said of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    pub file_id: [u8; 16],
    pub action: u32,
    pub info: FileInfo,
}

/// A CREATE response ([MS-SMB2] 2.2.14).
pub fn create_response(message: &[u8]) -> Option<Opened> {
    let b = HEADER;
    if u16_at(message, b)? != 89 {
        return None;
    }
    Some(Opened {
        action: u32_at(message, b + 4)?,
        info: FileInfo::parse(message, b + 8)?,
        file_id: message.get(b + 64..b + 80)?.try_into().ok()?,
    })
}

/// CLOSE ([MS-SMB2] 2.2.15).
pub fn close(file_id: &[u8; 16]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&24u16.to_le_bytes());
    // SMB2_CLOSE_FLAG_POSTQUERY_ATTRIB: the file's times and size back.
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(file_id);
    b
}

/// READ of `length` bytes at `offset` ([MS-SMB2] 2.2.19).
pub fn read(file_id: &[u8; 16], offset: u64, length: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&49u16.to_le_bytes());
    b.push(0x50); // Padding: the data's offset in the response
    b.push(0); // Flags
    b.extend_from_slice(&length.to_le_bytes());
    b.extend_from_slice(&offset.to_le_bytes());
    b.extend_from_slice(file_id);
    b.extend_from_slice(&0u32.to_le_bytes()); // MinimumCount
    b.extend_from_slice(&0u32.to_le_bytes()); // Channel
    b.extend_from_slice(&0u32.to_le_bytes()); // RemainingBytes
    b.extend_from_slice(&[0; 4]); // ReadChannelInfoOffset, Length
    with_buffer(b, &[])
}

/// A READ response's data ([MS-SMB2] 2.2.20).
pub fn read_response(message: &[u8]) -> Option<&[u8]> {
    let b = HEADER;
    let offset = *message.get(b + 2)? as usize;
    let length = u32_at(message, b + 4)? as usize;
    if length == 0 {
        return Some(&[]);
    }
    message.get(offset..offset.checked_add(length)?)
}

/// WRITE of `data` at `offset` ([MS-SMB2] 2.2.21).
pub fn write(file_id: &[u8; 16], offset: u64, data: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&49u16.to_le_bytes());
    b.extend_from_slice(&((HEADER + 48) as u16).to_le_bytes());
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&offset.to_le_bytes());
    b.extend_from_slice(file_id);
    b.extend_from_slice(&0u32.to_le_bytes()); // Channel
    b.extend_from_slice(&0u32.to_le_bytes()); // RemainingBytes
    b.extend_from_slice(&[0; 4]); // WriteChannelInfoOffset, Length
    b.extend_from_slice(&0u32.to_le_bytes()); // Flags
    with_buffer(b, data)
}

/// A WRITE response's Count.
pub fn write_response(message: &[u8]) -> Option<u32> {
    u32_at(message, HEADER + 4)
}

/// QUERY_DIRECTORY ([MS-SMB2] 2.2.33) for the entries matching
/// `pattern`.
pub fn query_directory(file_id: &[u8; 16], class: u8, flags: u8, pattern: &str, output: u32) -> Vec<u8> {
    let name = utf16(pattern);
    let mut b = Vec::new();
    b.extend_from_slice(&33u16.to_le_bytes());
    b.push(class);
    b.push(flags);
    b.extend_from_slice(&0u32.to_le_bytes()); // FileIndex
    b.extend_from_slice(file_id);
    b.extend_from_slice(&((HEADER + 32) as u16).to_le_bytes());
    b.extend_from_slice(&(name.len() as u16).to_le_bytes());
    b.extend_from_slice(&output.to_le_bytes());
    with_buffer(b, &name)
}

/// The output buffer of a QUERY_DIRECTORY or QUERY_INFO response
/// ([MS-SMB2] 2.2.34, 2.2.38): the same layout.
pub fn output_buffer(message: &[u8]) -> Option<&[u8]> {
    let b = HEADER;
    let offset = u16_at(message, b + 2)? as usize;
    let length = u32_at(message, b + 4)? as usize;
    if length == 0 {
        return Some(&[]);
    }
    message.get(offset..offset.checked_add(length)?)
}

/// A directory entry, from FileIdBothDirectoryInformation ([MS-FSCC]
/// 2.4.17) or FileDirectoryInformation (2.4.10).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    /// The 8.3 name, when the server gave one.
    pub short: String,
    pub info: FileInfo,
}

/// The entries of a QUERY_DIRECTORY's output buffer, linked by their
/// NextEntryOffset.
pub fn directory_entries(data: &[u8], class: u8) -> Option<Vec<DirEntry>> {
    let mut entries = Vec::new();
    let mut at = 0usize;
    loop {
        let next = u32_at(data, at)? as usize;
        // (EndOfFile before AllocationSize here.)
        let info = FileInfo {
            created: u64_at(data, at + 8)?,
            accessed: u64_at(data, at + 16)?,
            written: u64_at(data, at + 24)?,
            changed: u64_at(data, at + 32)?,
            size: u64_at(data, at + 40)?,
            allocation: u64_at(data, at + 48)?,
            attributes: u32_at(data, at + 56)?,
        };
        let name_length = u32_at(data, at + 60)? as usize;
        let (name_at, short) = match class {
            FILE_ID_BOTH_DIRECTORY_INFORMATION => {
                let short_length = (*data.get(at + 68)? as usize).min(24);
                (at + 104, from_utf16(data.get(at + 70..at + 70 + short_length)?))
            }
            _ => (at + 64, String::new()),
        };
        let name = from_utf16(data.get(name_at..name_at.checked_add(name_length)?)?);
        entries.push(DirEntry { name, short, info });
        if next == 0 {
            return Some(entries);
        }
        at = at.checked_add(next)?;
    }
}

/// QUERY_INFO ([MS-SMB2] 2.2.37) of one class of `kind` (file or file
/// system).
pub fn query_info(file_id: &[u8; 16], kind: u8, class: u8, output: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&41u16.to_le_bytes());
    b.push(kind);
    b.push(class);
    b.extend_from_slice(&output.to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes()); // InputBufferOffset: no input
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // InputBufferLength
    b.extend_from_slice(&0u32.to_le_bytes()); // AdditionalInformation
    b.extend_from_slice(&0u32.to_le_bytes()); // Flags
    b.extend_from_slice(file_id);
    // (No input: no Buffer byte, as the probe's requests Windows took.)
    b
}

/// SET_INFO ([MS-SMB2] 2.2.39) of one class of `kind`.
pub fn set_info(file_id: &[u8; 16], kind: u8, class: u8, data: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&33u16.to_le_bytes());
    b.push(kind);
    b.push(class);
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&((HEADER + 32) as u16).to_le_bytes());
    b.extend_from_slice(&0u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // AdditionalInformation
    b.extend_from_slice(file_id);
    with_buffer(b, data)
}

/// FileRenameInformation for SMB2 ([MS-FSCC] 2.4.37.2): the new name,
/// from the share's root.
pub fn rename_information(to: &str, replace: bool) -> Vec<u8> {
    let name = utf16(to);
    let mut b = vec![replace as u8];
    b.extend_from_slice(&[0; 7]);
    b.extend_from_slice(&0u64.to_le_bytes()); // RootDirectory
    b.extend_from_slice(&(name.len() as u32).to_le_bytes());
    b.extend_from_slice(&name);
    b
}

/// FileBasicInformation ([MS-FSCC] 2.4.7) setting the attributes alone
/// (zero times are left as they are).
pub fn basic_information_attributes(attributes: u32) -> Vec<u8> {
    let mut b = vec![0u8; 40];
    b[32..36].copy_from_slice(&attributes.to_le_bytes());
    b
}

/// FileBasicInformation's attributes.
pub fn basic_information(data: &[u8]) -> Option<FileInfo> {
    Some(FileInfo {
        created: u64_at(data, 0)?,
        accessed: u64_at(data, 8)?,
        written: u64_at(data, 16)?,
        changed: u64_at(data, 24)?,
        attributes: u32_at(data, 32)?,
        ..FileInfo::default()
    })
}

/// A volume, as FileFsVolumeInformation, FileFsSizeInformation and
/// FileFsAttributeInformation say ([MS-FSCC] 2.5).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Volume {
    pub label: String,
    pub serial: u32,
    pub file_system: String,
    pub flags: u32,
    pub max_component: u32,
    pub total_units: u64,
    pub free_units: u64,
    pub sectors_per_unit: u32,
    pub bytes_per_sector: u32,
}

impl Volume {
    /// FileFsVolumeInformation's label and serial number.
    pub fn read_volume(&mut self, data: &[u8]) -> Option<()> {
        self.serial = u32_at(data, 8)?;
        let length = u32_at(data, 12)? as usize;
        self.label = from_utf16(data.get(18..18 + length)?);
        Some(())
    }

    /// FileFsSizeInformation's units.
    pub fn read_size(&mut self, data: &[u8]) -> Option<()> {
        self.total_units = u64_at(data, 0)?;
        self.free_units = u64_at(data, 8)?;
        self.sectors_per_unit = u32_at(data, 16)?;
        self.bytes_per_sector = u32_at(data, 20)?;
        Some(())
    }

    /// FileFsAttributeInformation's flags, longest name and file system.
    pub fn read_attributes(&mut self, data: &[u8]) -> Option<()> {
        self.flags = u32_at(data, 0)?;
        self.max_component = u32_at(data, 4)?;
        let length = u32_at(data, 8)? as usize;
        self.file_system = from_utf16(data.get(12..12 + length)?);
        Some(())
    }

    pub fn unit_bytes(&self) -> u64 {
        u64::from(self.sectors_per_unit) * u64::from(self.bytes_per_sector)
    }
}
