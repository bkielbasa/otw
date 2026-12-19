//! NTLM (MS-NLMP) for HTTP authentication (#651): the client's three
//! messages, with NTLMv2 responses, as WinHTTP and WinINet send them.
//!
//! An exchange is a NEGOTIATE message (the client's first), the server's
//! CHALLENGE (its nonce, flags and target information) and the
//! client's AUTHENTICATE: the user's name and domain, an NTLMv2 response
//! proving the password, an exported session key encrypted with the
//! session base key (key exchange), and a MIC over the three messages.
//! The hashes are those of MS-NLMP section 3.3.2: NTOWFv2 is
//! HMAC-MD5(MD4(UNICODE(password)), UNICODE(UPPER(user) + domain)),
//! NTProofStr HMAC-MD5(NTOWFv2, server challenge + the client's blob),
//! the session base key HMAC-MD5(NTOWFv2, NTProofStr).
//!
//! What Windows sends was measured on Windows (Server 2025, build
//! 26100; `scripts/windows-oracle/auth651.c`, run 50504222517): with a
//! name and password a NEGOTIATE message of flags 0xE2088297 with no
//! domain or workstation, and an AUTHENTICATE message whose flags are
//! the two messages' common flags plus TARGET_INFO, whose layout has a
//! version and a MIC (the payload at 88: domain, user, workstation, LM
//! response, NT response, session key), whose LM response is 24 zeros,
//! and whose NTLMv2 blob is the server's target information with
//! MsvAvFlags (MIC present; only when the server sent a timestamp),
//! MsvAvChannelBindings (16 zeros: no TLS binding) and MsvAvTargetName
//! (`HTTP/` and the host) added, and MsvAvSingleHost before the channel
//! bindings (`single_host_data`). Over https the channel bindings are
//! the MD5 of RFC 5929's `tls-server-end-point` binding for the server's
//! certificate (`channel_bindings`), measured with
//! `scripts/windows-oracle/auth1005.cpp` "w86" (#1024, run 50516904481:
//! WinHTTP and WinINet, NTLM and Negotiate, a name and password or the
//! logged-on user's; a proxy's CONNECT has none, its TLS comes after).
//! The workstation is the computer's host name in lower case.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::hash::{md4, Md5};

// ── Hashes ──

fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut hash = Md5::default();
    for part in parts {
        hash.update(part);
    }
    hash.finish()
}

/// HMAC-MD5 (RFC 2104) of the parts, one after the other.
pub fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..16].copy_from_slice(&md5(&[key]));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner_pad: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    let outer_pad: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = vec![&inner_pad[..]];
    inner.extend_from_slice(parts);
    let inner = md5(&inner);
    md5(&[&outer_pad, &inner])
}

/// RC4: the session key's encryption (key exchange).
pub fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = core::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            byte ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
        })
        .collect()
}

fn unicode(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The NT hash of a password: MD4(UNICODE(password)).
pub fn nt_hash(password: &str) -> [u8; 16] {
    md4(&unicode(password))
}

/// NTOWFv2 (MS-NLMP 3.3.2) from the NT hash.
pub fn ntowf_v2(nt_hash: &[u8; 16], user: &str, domain: &str) -> [u8; 16] {
    hmac_md5(nt_hash, &[&unicode(&user.to_uppercase()), &unicode(domain)])
}

// ── Messages ──

pub const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";

/// NTLMSSP_NEGOTIATE_* (MS-NLMP 2.2.2.5).
pub const NEGOTIATE_UNICODE: u32 = 0x0000_0001;
pub const NEGOTIATE_SIGN: u32 = 0x0000_0010;
pub const NEGOTIATE_TARGET_INFO: u32 = 0x0080_0000;
pub const NEGOTIATE_KEY_EXCH: u32 = 0x4000_0000;
pub const NEGOTIATE_VERSION: u32 = 0x0200_0000;

/// The flags of Windows' NEGOTIATE message with a name and password:
/// 56, KEY_EXCH, 128, VERSION, EXTENDED_SESSIONSECURITY, ALWAYS_SIGN,
/// NTLM, LM_KEY, SIGN, REQUEST_TARGET, OEM, UNICODE (measured).
pub const NEGOTIATE_FLAGS: u32 = 0xE208_8297;

/// The version Windows names (10.0.26100, NTLM revision 15).
pub const VERSION: [u8; 8] = [10, 0, 0xf4, 0x65, 0, 0, 0, 0x0f];

/// MsvAv* (MS-NLMP 2.2.2.1).
const AV_EOL: u16 = 0;
const AV_TIMESTAMP: u16 = 7;
const AV_FLAGS: u16 = 6;
const AV_SINGLE_HOST: u16 = 8;
const AV_TARGET_NAME: u16 = 9;
const AV_CHANNEL_BINDINGS: u16 = 10;
/// MsvAvFlags: the AUTHENTICATE message has a MIC.
const AV_FLAG_MIC: u32 = 0x2;

/// NTLMSSP_NEGOTIATE_OEM_DOMAIN_SUPPLIED and _OEM_WORKSTATION_SUPPLIED.
pub const NEGOTIATE_OEM_SUPPLIED: u32 = 0x0000_3000;

/// The workgroup a computer that is in no domain is in: the domain
/// Windows names in its NEGOTIATE message for the logged-on user
/// (measured: `WORKGROUP` on the runner, NetGetJoinInformation's
/// NetSetupWorkgroupName).
pub const WORKGROUP: &str = "WORKGROUP";

/// The client's first message with the logged-on user's credentials:
/// Windows' flags plus OEM_DOMAIN_SUPPLIED and OEM_WORKSTATION_SUPPLIED
/// (0xE208B297), the computer's NetBIOS name (`workstation`, in upper
/// case) and its workgroup in OEM characters, the workstation's first
/// (measured, `scripts/windows-oracle/auth1005.cpp`: the same message
/// under NTLM, under Negotiate in SPNEGO, to a server and to a proxy).
pub fn negotiate_default(workstation: &str, domain: &str) -> Vec<u8> {
    let workstation = workstation.to_uppercase();
    let domain = domain.to_uppercase();
    let header = 40;
    let mut m = Vec::with_capacity(header + workstation.len() + domain.len());
    m.extend_from_slice(SIGNATURE);
    m.extend_from_slice(&1u32.to_le_bytes());
    m.extend_from_slice(&(NEGOTIATE_FLAGS | NEGOTIATE_OEM_SUPPLIED).to_le_bytes());
    let field = |m: &mut Vec<u8>, length: usize, offset: usize| {
        m.extend_from_slice(&(length as u16).to_le_bytes());
        m.extend_from_slice(&(length as u16).to_le_bytes());
        m.extend_from_slice(&(offset as u32).to_le_bytes());
    };
    field(&mut m, domain.len(), header + workstation.len());
    field(&mut m, workstation.len(), header);
    m.extend_from_slice(&VERSION);
    m.extend_from_slice(workstation.as_bytes());
    m.extend_from_slice(domain.as_bytes());
    m
}

/// The client's first message.
pub fn negotiate() -> Vec<u8> {
    let mut m = Vec::with_capacity(40);
    m.extend_from_slice(SIGNATURE);
    m.extend_from_slice(&1u32.to_le_bytes());
    m.extend_from_slice(&NEGOTIATE_FLAGS.to_le_bytes());
    // No domain, no workstation: empty fields at offset 0.
    m.extend_from_slice(&[0; 16]);
    m.extend_from_slice(&VERSION);
    m
}

/// A server's CHALLENGE message, taken apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    pub flags: u32,
    pub server_challenge: [u8; 8],
    pub target_info: Vec<u8>,
}

/// A message's field (length, room, offset at `at`): its bytes.
pub(crate) fn field(message: &[u8], at: usize) -> Option<&[u8]> {
    let length = u16::from_le_bytes(message.get(at..at + 2)?.try_into().ok()?) as usize;
    let offset = u32::from_le_bytes(message.get(at + 4..at + 8)?.try_into().ok()?) as usize;
    if length == 0 {
        return Some(&[]);
    }
    message.get(offset..offset.checked_add(length)?)
}

impl Challenge {
    pub fn parse(message: &[u8]) -> Option<Challenge> {
        if message.get(..8)? != SIGNATURE || u32::from_le_bytes(message.get(8..12)?.try_into().ok()?) != 2 {
            return None;
        }
        let flags = u32::from_le_bytes(message.get(20..24)?.try_into().ok()?);
        let server_challenge = message.get(24..32)?.try_into().ok()?;
        let target_info = if flags & NEGOTIATE_TARGET_INFO != 0 { field(message, 40)?.to_vec() } else { Vec::new() };
        Some(Challenge { flags, server_challenge, target_info })
    }

    /// The target information's pairs (id, value), up to MsvAvEOL.
    pub fn pairs(&self) -> Vec<(u16, Vec<u8>)> {
        let mut pairs = Vec::new();
        let info = &self.target_info;
        let mut at = 0;
        while at + 4 <= info.len() {
            let id = u16::from_le_bytes([info[at], info[at + 1]]);
            let length = u16::from_le_bytes([info[at + 2], info[at + 3]]) as usize;
            if id == AV_EOL || at + 4 + length > info.len() {
                break;
            }
            pairs.push((id, info[at + 4..at + 4 + length].to_vec()));
            at += 4 + length;
        }
        pairs
    }

    /// The server's MsvAvTimestamp (a FILETIME), if it sent one.
    pub fn timestamp(&self) -> Option<u64> {
        self.pairs().into_iter().find(|(id, v)| *id == AV_TIMESTAMP && v.len() == 8).map(|(_, v)| u64::from_le_bytes(v[..8].try_into().unwrap()))
    }
}

/// Who authenticates: the name and domain sent, and the password's NT
/// hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub user: String,
    pub domain: String,
    pub nt_hash: [u8; 16],
}

impl Identity {
    /// A name as a program gives it: `DOMAIN\\user`; a user principal
    /// name (`user@domain`) goes whole with no domain; a bare name is the
    /// computer's own account (`local`: its host name), as Windows sends
    /// them (measured).
    pub fn new(name: &str, password: &str, local: &str) -> Identity {
        let (domain, user) = match name.split_once('\\') {
            Some((domain, user)) => (domain, user),
            None if name.contains('@') => ("", name),
            None => (local, name),
        };
        Identity { user: user.to_string(), domain: domain.to_string(), nt_hash: nt_hash(password) }
    }
}

/// What the client brings to an AUTHENTICATE message besides the
/// identity: its random numbers, the time when the server gave none, its
/// workstation, and the service's name (`HTTP/host`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub client_challenge: [u8; 8],
    pub exported_session_key: [u8; 16],
    /// Now, as a FILETIME (used when the challenge has no timestamp).
    pub now: u64,
    pub workstation: String,
    pub target_name: String,
    /// MsvAvChannelBindings: zeros, or `channel_bindings` over https.
    pub channel_bindings: [u8; 16],
    /// MsvAvSingleHost's value (`single_host_data`); none when empty.
    pub single_host: Vec<u8>,
}

/// MsvAvSingleHost's Single_Host_Data as Windows sends it (measured,
/// #1024): its size (80), four zero bytes, eight bytes of custom data
/// (four zeros, then the client's integrity level: 0x3000 for the
/// elevated runner, 0x2000 for a Medium process) and the machine's 64
/// random bytes (the same for every user and process of a machine,
/// other on each runner).
pub fn single_host_data(integrity: u32, machine: &[u8; 64]) -> Vec<u8> {
    let mut data = 80u32.to_le_bytes().to_vec();
    data.extend_from_slice(&[0; 8]);
    data.extend_from_slice(&integrity.to_le_bytes());
    data.extend_from_slice(machine);
    data
}

/// A server certificate's channel bindings for MsvAvChannelBindings
/// (MS-NLMP 3.1.5.1.2 with RFC 5929): the MD5 of a
/// gss_channel_bindings_struct with no addresses whose application data
/// is `tls-server-end-point:` and the certificate's hash: SHA-256 unless
/// it is signed with SHA-384 or SHA-512, then that (measured: Windows'
/// for two self-signed SHA-256 certificates).
pub fn channel_bindings(certificate: &[u8]) -> [u8; 16] {
    use sha2::Digest;
    let hash = match signature_hash(certificate) {
        Some(384) => sha2::Sha384::digest(certificate).to_vec(),
        Some(512) => sha2::Sha512::digest(certificate).to_vec(),
        _ => sha2::Sha256::digest(certificate).to_vec(),
    };
    let mut application = b"tls-server-end-point:".to_vec();
    application.extend_from_slice(&hash);
    let mut data = vec![0u8; 16];
    data.extend_from_slice(&(application.len() as u32).to_le_bytes());
    data.extend_from_slice(&application);
    md5(&[&data])
}

/// The hash of a certificate's signature algorithm when it is SHA-384 or
/// SHA-512, with RSA or ECDSA (RSA-PSS, whose hash is in its
/// parameters, is taken as SHA-256).
fn signature_hash(certificate: &[u8]) -> Option<u32> {
    // sha384WithRSAEncryption, sha512WithRSAEncryption,
    // ecdsa-with-SHA384, ecdsa-with-SHA512.
    const OIDS: [(&[u8], u32); 4] = [
        (&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0c], 384),
        (&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0d], 512),
        (&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03], 384),
        (&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x04], 512),
    ];
    // Certificate ::= SEQUENCE { tbsCertificate, signatureAlgorithm
    // SEQUENCE { OID, ... }, signature }: the OID after the TBS part.
    let (_, body, _) = der_element(certificate)?;
    let (_, _, rest) = der_element(body)?;
    let (_, algorithm, _) = der_element(rest)?;
    let (tag, oid, _) = der_element(algorithm)?;
    if tag != 0x06 {
        return None;
    }
    OIDS.iter().find(|(known, _)| *known == oid).map(|&(_, bits)| bits)
}

/// One DER element: its tag, its content and what follows it.
fn der_element(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *data.first()?;
    let first = *data.get(1)? as usize;
    let (length, at) = if first < 0x80 {
        (first, 2)
    } else {
        let count = first & 0x7f;
        if count == 0 || count > 3 {
            return None;
        }
        let mut length = 0usize;
        for i in 0..count {
            length = length << 8 | *data.get(2 + i)? as usize;
        }
        (length, 2 + count)
    };
    let end = at.checked_add(length)?;
    Some((tag, data.get(at..end)?, &data[end..]))
}

fn pair(out: &mut Vec<u8>, id: u16, value: &[u8]) {
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&(value.len() as u16).to_le_bytes());
    out.extend_from_slice(value);
}

/// The NTLMv2 client blob's target information: the server's, with
/// MsvAvFlags (a MIC) when the server sent a timestamp, MsvAvSingleHost,
/// MsvAvChannelBindings and MsvAvTargetName (MS-NLMP 3.1.5.1.2), as
/// Windows adds them (measured, with a timestamp and without).
fn client_target_info(challenge: &Challenge, context: &Context, mic: bool) -> Vec<u8> {
    let mut info = Vec::new();
    for (id, value) in challenge.pairs() {
        if id != AV_FLAGS {
            pair(&mut info, id, &value);
        }
    }
    if mic {
        let flags = challenge.pairs().into_iter().find(|(id, v)| *id == AV_FLAGS && v.len() == 4).map_or(0, |(_, v)| u32::from_le_bytes(v[..4].try_into().unwrap()));
        pair(&mut info, AV_FLAGS, &(flags | AV_FLAG_MIC).to_le_bytes());
    }
    if !context.single_host.is_empty() {
        pair(&mut info, AV_SINGLE_HOST, &context.single_host);
    }
    pair(&mut info, AV_CHANNEL_BINDINGS, &context.channel_bindings);
    pair(&mut info, AV_TARGET_NAME, &unicode(&context.target_name));
    pair(&mut info, AV_EOL, &[]);
    info
}

/// The NTLMv2 response: NTProofStr and the blob it proves, and the
/// session base key.
pub fn ntlm_v2_response(response_key: &[u8; 16], server_challenge: &[u8; 8], client_challenge: &[u8; 8], time: u64, target_info: &[u8]) -> (Vec<u8>, [u8; 16]) {
    let mut blob = vec![1, 1, 0, 0, 0, 0, 0, 0];
    blob.extend_from_slice(&time.to_le_bytes());
    blob.extend_from_slice(client_challenge);
    blob.extend_from_slice(&[0; 4]);
    blob.extend_from_slice(target_info);
    blob.extend_from_slice(&[0; 4]);
    let proof = hmac_md5(response_key, &[server_challenge, &blob]);
    let session_base_key = hmac_md5(response_key, &[&proof]);
    let mut response = proof.to_vec();
    response.extend_from_slice(&blob);
    (response, session_base_key)
}

/// LMv2's response: HMAC-MD5(NTOWFv2, server + client challenge) and the
/// client challenge.
pub fn lm_v2_response(response_key: &[u8; 16], server_challenge: &[u8; 8], client_challenge: &[u8; 8]) -> Vec<u8> {
    let mut response = hmac_md5(response_key, &[server_challenge, client_challenge]).to_vec();
    response.extend_from_slice(client_challenge);
    response
}

/// The AUTHENTICATE message answering `challenge_message` (which
/// answered `negotiate_message`).
pub fn authenticate(negotiate_message: &[u8], challenge_message: &[u8], identity: &Identity, context: &Context) -> Option<Vec<u8>> {
    authenticate_keyed(negotiate_message, challenge_message, identity, context).map(|(message, _)| message)
}

/// The AUTHENTICATE message, and the session's keys and flags (for
/// signing what follows: SPNEGO's mechListMIC).
pub fn authenticate_keyed(negotiate_message: &[u8], challenge_message: &[u8], identity: &Identity, context: &Context) -> Option<(Vec<u8>, Session)> {
    let challenge = Challenge::parse(challenge_message)?;
    let negotiated = u32::from_le_bytes(negotiate_message.get(12..16)?.try_into().ok()?);
    let flags = (challenge.flags & negotiated) | (challenge.flags & NEGOTIATE_TARGET_INFO);
    let response_key = ntowf_v2(&identity.nt_hash, &identity.user, &identity.domain);
    let timestamp = challenge.timestamp();
    let info = client_target_info(&challenge, context, timestamp.is_some());
    let (nt, session_base_key) = ntlm_v2_response(&response_key, &challenge.server_challenge, &context.client_challenge, timestamp.unwrap_or(context.now), &info);
    // Windows sends no LM response (24 zeros) and a MIC, with the
    // server's timestamp and without (measured).
    let lm = vec![0; 24];
    let (key, exported) = if flags & NEGOTIATE_KEY_EXCH != 0 {
        (rc4(&session_base_key, &context.exported_session_key), context.exported_session_key)
    } else {
        (Vec::new(), session_base_key)
    };
    let fields: [Vec<u8>; 6] = [
        lm,
        nt,
        unicode(&identity.domain),
        unicode(&identity.user),
        unicode(&context.workstation),
        key,
    ];
    let header = 64 + 8 + 16;
    // Fields in the header's order (LM, NT, domain, user, workstation,
    // key); the payload in Windows' (domain, user, workstation, LM, NT,
    // key).
    let mut offsets = [0usize; 6];
    let mut at = header;
    for index in [2, 3, 4, 0, 1, 5] {
        offsets[index] = at;
        at += fields[index].len();
    }
    let mut m = Vec::with_capacity(at);
    m.extend_from_slice(SIGNATURE);
    m.extend_from_slice(&3u32.to_le_bytes());
    for (value, offset) in fields.iter().zip(offsets) {
        m.extend_from_slice(&(value.len() as u16).to_le_bytes());
        m.extend_from_slice(&(value.len() as u16).to_le_bytes());
        m.extend_from_slice(&(offset as u32).to_le_bytes());
    }
    m.extend_from_slice(&flags.to_le_bytes());
    m.extend_from_slice(&VERSION);
    m.extend_from_slice(&[0; 16]);
    for index in [2, 3, 4, 0, 1, 5] {
        m.extend_from_slice(&fields[index]);
    }
    let code = hmac_md5(&exported, &[negotiate_message, challenge_message, &m]);
    m[72..88].copy_from_slice(&code);
    Some((m, Session { flags, exported_session_key: exported }))
}

/// NTLMSSP_NEGOTIATE_128 and _56: the sealing key's length.
const NEGOTIATE_128: u32 = 0x2000_0000;
const NEGOTIATE_56: u32 = 0x8000_0000;

/// An authenticated session: its flags and exported session key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub flags: u32,
    pub exported_session_key: [u8; 16],
}

impl Session {
    /// The client's signature of `message`, sequence number `sequence`
    /// (MS-NLMP 3.4.4.2, extended session security): version 1, the
    /// first eight bytes of HMAC-MD5 under the client's signing key,
    /// sealed with RC4 under the client's sealing key when keys were
    /// exchanged, and the sequence number. The RC4 state is the
    /// session's, so this is right for the session's first signature,
    /// which is what SPNEGO's mechListMIC is.
    pub fn client_signature(&self, message: &[u8], sequence: u32) -> [u8; 16] {
        self.signature("client-to-server", message, sequence)
    }

    /// The server's signature, with the server-to-client keys: what a
    /// server's SPNEGO mechListMIC is (#1024), the first it signs. (The
    /// tests' servers sign with it; Windows takes a final token whatever
    /// its mechListMIC, and so does OTW.)
    #[cfg(test)]
    pub fn server_signature(&self, message: &[u8], sequence: u32) -> [u8; 16] {
        self.signature("server-to-client", message, sequence)
    }

    fn signature(&self, direction: &str, message: &[u8], sequence: u32) -> [u8; 16] {
        let key = &self.exported_session_key;
        let signing = md5(&[key, format!("session key to {direction} signing key magic constant\0").as_bytes()]);
        let sealing_key: &[u8] = if self.flags & NEGOTIATE_128 != 0 {
            key
        } else if self.flags & NEGOTIATE_56 != 0 {
            &key[..7]
        } else {
            &key[..5]
        };
        let sealing = md5(&[sealing_key, format!("session key to {direction} sealing key magic constant\0").as_bytes()]);
        let sequence = sequence.to_le_bytes();
        let mut checksum = hmac_md5(&signing, &[&sequence, message])[..8].to_vec();
        if self.flags & NEGOTIATE_KEY_EXCH != 0 {
            checksum = rc4(&sealing, &checksum);
        }
        let mut signature = [0u8; 16];
        signature[..4].copy_from_slice(&1u32.to_le_bytes());
        signature[4..12].copy_from_slice(&checksum);
        signature[12..].copy_from_slice(&sequence);
        signature
    }
}

/// A random client context for an exchange with `host`, from the
/// computer whose host name is `local` (its workstation name, in lower
/// case; `localhost`'s service is named after it, its canonical name, as
/// Windows names it), with no channel bindings or MsvAvSingleHost.
pub fn context_for(host: &str, local: &str) -> Context {
    let mut random = [0u8; 24];
    crate::win32::nt::fill_random(&mut random, 0x4e54);
    let workstation = local.to_lowercase();
    let host = if host.eq_ignore_ascii_case("localhost") { workstation.clone() } else { host.to_string() };
    Context {
        client_challenge: random[..8].try_into().unwrap(),
        exported_session_key: random[8..].try_into().unwrap(),
        now: crate::win32::clock::filetime_of_us(crate::win32::clock::now_us()),
        workstation,
        target_name: format!("HTTP/{host}"),
        channel_bindings: [0; 16],
        single_host: Vec::new(),
    }
}

#[cfg(test)]
#[path = "ntlm_tests.rs"]
mod tests;
