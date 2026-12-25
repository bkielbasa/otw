//! BCryptEncrypt and BCryptDecrypt (#1611): (key, input, size, padding
//! info, IV, IV size, output, output size, &result, flags). The block
//! modes with BCRYPT_BLOCK_PADDING and the key's own IV, GCM and CCM with
//! BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO (GCM's chained calls keep their
//! GHASH in the caller's MAC context, the counter in its IV buffer, as
//! Windows' do), ChaCha20-Poly1305, RC4 and (#1638) XTS-AES, with the statuses and sizes
//! Windows 11 gave (scripts/windows-oracle/bcrypt1611.c).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::cng_cipher::{self, Block, Gcm};
use crate::win32::cng_keys::{
    bytes_at, key, with_key, Cipher, Key, Mode, STATUS_AUTH_TAG_MISMATCH, STATUS_BUFFER_TOO_SMALL, STATUS_DATA_ERROR,
    STATUS_INVALID_BUFFER_SIZE, STATUS_INVALID_HANDLE, STATUS_INVALID_PARAMETER, STATUS_NOT_SUPPORTED, STATUS_SUCCESS,
};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const BLOCK_PADDING: u32 = 1;
/// BCRYPT_AUTH_MODE_CHAIN_CALLS_FLAG, BCRYPT_AUTH_MODE_IN_PROGRESS_FLAG.
const CHAIN_CALLS: u32 = 1;
const IN_PROGRESS: u32 = 2;

/// The arguments, by name; the pointers whole (a 64-bit program's may be
/// above 4 GiB with a low half of 0, #2102).
struct Call {
    decrypt: bool,
    input: u64,
    in_len: u32,
    info: u64,
    iv: u64,
    iv_len: u32,
    output: u64,
    out_len: u32,
    result: u64,
    flags: u32,
}

pub fn crypt(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], decrypt: bool) -> u32 {
    let Some(mut key) = key(ctx, args[0]) else {
        return STATUS_INVALID_HANDLE;
    };
    let whole = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let call = Call {
        decrypt,
        input: whole(1),
        in_len: args[2],
        info: whole(3),
        iv: whole(4),
        iv_len: args[5],
        output: whole(6),
        out_len: args[7],
        result: whole(8),
        flags: args[9],
    };
    if call.result == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let status = match (key.cipher, key.mode) {
        (Cipher::Rc4, _) => rc4(memory, &mut key, &call),
        (Cipher::ChaCha, _) => chacha(memory, &key, &call),
        (Cipher::Xts, _) => xts(memory, &key, &call),
        (c, Mode::Gcm | Mode::Ccm) if c == Cipher::Aes => aead(memory, &key, &call),
        (c, _) if c.is_block() => block(memory, &mut key, &call),
        _ => STATUS_NOT_SUPPORTED,
    };
    with_key(ctx, args[0], |slot| {
        slot.iv = key.iv;
        slot.rc4 = key.rc4;
    });
    status
}

fn put_result(memory: &mut dyn GuestMemory, call: &Call, value: u32) {
    let _ = memory.write_u32_at(call.result, value);
}

fn block(memory: &mut dyn GuestMemory, key: &mut Key, call: &Call) -> u32 {
    if call.flags & !BLOCK_PADDING != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let size = key.cipher.block_length();
    let padding = call.flags & BLOCK_PADDING != 0;
    let need = if padding && !call.decrypt { (call.in_len / size + 1) * size } else { call.in_len };
    put_result(memory, call, need);
    if call.input == 0 && call.in_len != 0 || !call.decrypt && call.input == 0 && call.output != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let chained = matches!(key.mode, Mode::Cbc | Mode::Cfb);
    if call.iv != 0 && (!chained) {
        return STATUS_INVALID_PARAMETER;
    }
    if call.iv != 0 && call.iv_len < size {
        return STATUS_INVALID_BUFFER_SIZE;
    }
    // Padded encryption takes any length; padded decryption whole blocks.
    let unit = if padding && call.decrypt { size } else { key.segment.max(1) };
    if !(padding && !call.decrypt) && call.in_len % unit != 0 {
        return STATUS_INVALID_BUFFER_SIZE;
    }
    if call.output == 0 || call.in_len == 0 && call.decrypt {
        return STATUS_SUCCESS;
    }
    let short = if call.decrypt && padding { call.out_len < call.in_len - size } else { call.out_len < need };
    if short {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let mut data = bytes_at(memory,call.input, call.in_len);
    if padding && !call.decrypt {
        let pad = (need - call.in_len) as u8;
        data.resize(need as usize, pad);
    }
    let mut iv = if call.iv != 0 { bytes_at(memory,call.iv, size) } else { key.iv.clone() };
    let Some(cipher) = key.block.as_ref() else {
        return STATUS_INVALID_HANDLE;
    };
    run_mode(cipher, key.mode, key.segment as usize, &mut data, &mut iv, call.decrypt);
    // The key keeps the IV a call leaves, given or its own; a padded call
    // (a message's last) leaves it zeros, also when its padding is refused.
    if chained {
        if call.iv != 0 {
            let _ = memory.write_bytes_at(call.iv, &iv);
        }
        key.iv = if padding { vec![0; size as usize] } else { iv };
    }
    if !(call.decrypt && padding) {
        let _ = memory.write_bytes_at(call.output, &data);
        return STATUS_SUCCESS;
    }
    unpad(memory, call, &data, size)
}

pub fn run_mode(cipher: &Block, mode: Mode, segment: usize, data: &mut [u8], iv: &mut [u8], decrypt: bool) {
    match mode {
        Mode::Cbc => cng_cipher::cbc(cipher, data, iv, decrypt),
        Mode::Cfb => cng_cipher::cfb(cipher, data, iv, segment, decrypt),
        _ => cng_cipher::ecb(cipher, data, decrypt),
    }
}

/// Decrypted padded data out: all but the last block, of the last block
/// (block - pad) mod block bytes, and the size (data - pad, wrapping for
/// a pad byte over the size), as Windows writes them also for padding it
/// refuses (a pad byte of 0, over the block, or other bytes not the pad).
fn unpad(memory: &mut dyn GuestMemory, call: &Call, data: &[u8], size: u32) -> u32 {
    let pad = u32::from(*data.last().unwrap_or(&0));
    let len = data.len() as u32;
    let written = (len - size) + (size.wrapping_sub(pad) % size);
    let _ = memory.write_bytes_at(call.output, &data[..written.min(call.out_len) as usize]);
    let valid = (1..=size).contains(&pad) && data[(len - pad) as usize..].iter().all(|&b| u32::from(b) == pad);
    let result = len.wrapping_sub(pad);
    put_result(memory, call, result);
    if !valid {
        return STATUS_DATA_ERROR;
    }
    if result > call.out_len {
        return STATUS_BUFFER_TOO_SMALL;
    }
    STATUS_SUCCESS
}

fn rc4(memory: &mut dyn GuestMemory, key: &mut Key, call: &Call) -> u32 {
    put_result(memory, call, call.in_len);
    if call.iv != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    if call.output == 0 {
        return STATUS_SUCCESS;
    }
    if call.out_len < call.in_len {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let mut data = bytes_at(memory,call.input, call.in_len);
    if let Some(stream) = key.rc4.as_mut() {
        stream.apply(&mut data);
    }
    let _ = memory.write_bytes_at(call.output, &data);
    STATUS_SUCCESS
}

/// BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO's fields' offsets: nonce,
/// its size, data, its size, tag, its size, MAC context, its size,
/// cbAAD, cbData (a ULONGLONG), dwFlags; and the structure's size.
struct Layout {
    nonce: u64,
    aad: u64,
    tag: u64,
    mac: u64,
    cb_aad: u64,
    cb_data: u64,
    flags: u64,
    size: u32,
}

const LAYOUT32: Layout = Layout { nonce: 8, aad: 16, tag: 24, mac: 32, cb_aad: 40, cb_data: 48, flags: 56, size: 64 };
const LAYOUT64: Layout = Layout { nonce: 8, aad: 24, tag: 40, mac: 56, cb_aad: 68, cb_data: 72, flags: 80, size: 88 };

/// A pointer and the ULONG after it (at the next pointer-sized slot's
/// start in 32-bit, 8 bytes on in 64-bit).
/// The pointer whole (a 64-bit program's buffers may be above 4 GiB).
fn field(memory: &mut dyn GuestMemory, at: u64) -> (u64, u32) {
    let ptr = memory.read_ptr_at(at).unwrap_or(0);
    let len = memory.read_u32_at(at + u64::from(memory.ptr_size())).unwrap_or(0);
    (ptr, len)
}

struct Info {
    base: u64,
    layout: &'static Layout,
    nonce: Vec<u8>,
    aad: Vec<u8>,
    tag: (u64, u32),
    mac: (u64, u32),
    flags: u32,
}

/// The structure, or the status that refuses it.
fn read_info(memory: &mut dyn GuestMemory, call: &Call) -> Result<Info, u32> {
    if call.info == 0 {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let layout = if memory.ptr_size() == 8 { &LAYOUT64 } else { &LAYOUT32 };
    let size = memory.read_u32_at(call.info).unwrap_or(0);
    let version = memory.read_u32_at(call.info + 4).unwrap_or(0);
    if version != 1 || size < layout.size {
        return Err(STATUS_INVALID_PARAMETER);
    }
    let (nonce, nonce_len) = field(memory, call.info + layout.nonce);
    let (aad, aad_len) = field(memory, call.info + layout.aad);
    Ok(Info {
        base: call.info,
        layout,
        nonce: bytes_at(memory,nonce, nonce_len),
        aad: bytes_at(memory,aad, aad_len),
        tag: field(memory, call.info + layout.tag),
        mac: field(memory, call.info + layout.mac),
        flags: memory.read_u32_at(call.info + layout.flags).unwrap_or(0),
    })
}

/// The tag a decryption is checked against, or an encryption's written.
fn tag_matches(memory: &mut dyn GuestMemory, info: &Info, tag: &[u8]) -> bool {
    cng_cipher::same(&bytes_at(memory, info.tag.0, info.tag.1), &tag[..info.tag.1 as usize])
}

fn aead(memory: &mut dyn GuestMemory, key: &Key, call: &Call) -> u32 {
    let gcm = key.mode == Mode::Gcm;
    let padding = call.flags & BLOCK_PADDING != 0;
    let need = if padding { call.in_len.div_ceil(16).max(1) * 16 } else { call.in_len };
    put_result(memory, call, need);
    if call.flags != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let info = match read_info(memory, call) {
        Ok(info) => info,
        Err(status) => return status,
    };
    let tag_ok = if gcm { (12..=16).contains(&info.tag.1) } else { (4..=16).contains(&info.tag.1) && info.tag.1 % 2 == 0 };
    let nonce_ok = if gcm { !info.nonce.is_empty() } else { (7..=13).contains(&info.nonce.len()) };
    if !tag_ok || !nonce_ok || info.tag.0 == 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let Some(cipher) = key.block.as_ref() else {
        return STATUS_INVALID_HANDLE;
    };
    if info.flags & (CHAIN_CALLS | IN_PROGRESS) != 0 {
        if !gcm || info.mac.1 < 16 || info.mac.0 == 0 || call.iv == 0 {
            return STATUS_INVALID_PARAMETER;
        }
        return chained(memory, cipher, call, &info);
    }
    if call.output == 0 {
        return STATUS_SUCCESS;
    }
    if call.out_len < call.in_len {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let mut data = bytes_at(memory,call.input, call.in_len);
    let tag_len = info.tag.1 as usize;
    if gcm {
        let mut state = Gcm::new(cipher, &info.nonce);
        state.aad(&info.aad);
        state.crypt(cipher, &mut data, call.decrypt);
        let tag = state.tag(cipher);
        // GCM writes the plaintext also when the tag is not its.
        let _ = memory.write_bytes_at(call.output, &data);
        finish_tag(memory, &info, call, &tag)
    } else if call.decrypt {
        let tag = cng_cipher::ccm_decrypt(cipher, &info.nonce, &info.aad, &mut data, tag_len);
        if !tag_matches(memory, &info, &tag) {
            // CCM writes zeros instead.
            let _ = memory.write_bytes_at(call.output, &vec![0; data.len()]);
            return STATUS_AUTH_TAG_MISMATCH;
        }
        let _ = memory.write_bytes_at(call.output, &data);
        STATUS_SUCCESS
    } else {
        let tag = cng_cipher::ccm_encrypt(cipher, &info.nonce, &info.aad, &mut data, tag_len);
        let _ = memory.write_bytes_at(call.output, &data);
        let _ = memory.write_bytes_at(info.tag.0, &tag);
        STATUS_SUCCESS
    }
}

/// An encryption's tag written, a decryption's checked.
fn finish_tag(memory: &mut dyn GuestMemory, info: &Info, call: &Call, tag: &[u8]) -> u32 {
    if call.decrypt {
        if !tag_matches(memory, info, tag) {
            return STATUS_AUTH_TAG_MISMATCH;
        }
    } else {
        let _ = memory.write_bytes_at(info.tag.0, &tag[..info.tag.1 as usize]);
    }
    STATUS_SUCCESS
}

/// One of GCM's chained calls: the first (no BCRYPT_AUTH_MODE_IN_PROGRESS_FLAG)
/// takes the additional data, every one but the last (with
/// BCRYPT_AUTH_MODE_CHAIN_CALLS_FLAG) whole blocks; the last makes the tag
/// and clears the IV buffer, cbAAD, cbData and the in-progress flag.
fn chained(memory: &mut dyn GuestMemory, cipher: &Block, call: &Call, info: &Info) -> u32 {
    let more = info.flags & CHAIN_CALLS != 0;
    if more && call.in_len % 16 != 0 {
        return STATUS_INVALID_BUFFER_SIZE;
    }
    if call.output == 0 {
        return STATUS_SUCCESS;
    }
    if call.out_len < call.in_len {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let base = info.base;
    let layout = info.layout;
    let mut state = Gcm::new(cipher, &info.nonce);
    if info.flags & IN_PROGRESS == 0 {
        state.aad(&info.aad);
    } else {
        let mac = bytes_at(memory,info.mac.0, 16);
        state.y = u128::from_be_bytes(mac[..16].try_into().unwrap_or([0; 16]));
        state.aad_len = u64::from(memory.read_u32_at(base + layout.cb_aad).unwrap_or(0));
        state.data_len = memory.read_u64_at(base + layout.cb_data).unwrap_or(0);
        state.counter = state.counter.wrapping_add((state.data_len / 16) as u32);
    }
    let mut data = bytes_at(memory,call.input, call.in_len);
    state.crypt(cipher, &mut data, call.decrypt);
    let _ = memory.write_bytes_at(call.output, &data);
    if more {
        let _ = memory.write_bytes_at(info.mac.0, &state.y.to_be_bytes());
        let _ = memory.write_u32_at(base + layout.cb_aad, state.aad_len as u32);
        let _ = memory.write_u64_at(base + layout.cb_data, state.data_len);
        let _ = memory.write_u32_at(base + layout.flags, info.flags | IN_PROGRESS);
        let mut next = state.j0;
        next[12..].copy_from_slice(&state.counter.wrapping_add(1).to_be_bytes());
        let _ = memory.write_bytes_at(call.iv, &next[..call.iv_len.min(16) as usize]);
        return STATUS_SUCCESS;
    }
    let tag = state.tag(cipher);
    let status = finish_tag(memory, info, call, &tag);
    if status == STATUS_SUCCESS {
        let _ = memory.write_bytes_at(call.iv, &vec![0; call.iv_len as usize]);
        let _ = memory.write_u32_at(base + layout.cb_aad, 0);
        let _ = memory.write_u64_at(base + layout.cb_data, 0);
        let _ = memory.write_u32_at(base + layout.flags, info.flags & !IN_PROGRESS);
    }
    status
}

/// XTS-AES (#1638): whole data units of the key's MessageBlockLength (it
/// must be set first), the IV the first unit's number (8 bytes,
/// little-endian; each next unit the next number), no flags; any of those
/// wrong STATUS_INVALID_PARAMETER with no size written. The IV buffer and
/// the key's IV are left as they were.
fn xts(memory: &mut dyn GuestMemory, key: &Key, call: &Call) -> u32 {
    let unit = key.segment as usize;
    if call.flags != 0 || unit == 0 || call.iv == 0 || call.iv_len != 8 || call.in_len == 0 || call.in_len as usize % unit != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    put_result(memory, call, call.in_len);
    if call.output == 0 {
        return STATUS_SUCCESS;
    }
    if call.out_len < call.in_len {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let (Some(data_key), Some(tweak_key)) = (key.block.as_ref(), key.tweak.as_ref()) else {
        return STATUS_INVALID_HANDLE;
    };
    let first = u64::from_le_bytes(bytes_at(memory, call.iv, 8).try_into().unwrap_or([0; 8]));
    let mut data = bytes_at(memory,call.input, call.in_len);
    for (i, chunk) in data.chunks_mut(unit).enumerate() {
        // Past 2^64 - 1 the number goes on into the tweak's high half
        // (not measured).
        cng_cipher::xts(data_key, tweak_key, chunk, u128::from(first) + i as u128, call.decrypt);
    }
    let _ = memory.write_bytes_at(call.output, &data);
    STATUS_SUCCESS
}

/// ChaCha20-Poly1305 (RFC 8439): a 12-byte nonce, a 16-byte tag, one call.
fn chacha(memory: &mut dyn GuestMemory, key: &Key, call: &Call) -> u32 {
    use chacha20poly1305::aead::{AeadInPlace, KeyInit};
    put_result(memory, call, call.in_len);
    if call.flags != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    let info = match read_info(memory, call) {
        Ok(info) => info,
        Err(status) => return status,
    };
    if info.nonce.len() != 12 || info.tag.1 != 16 || info.tag.0 == 0 || info.flags & (CHAIN_CALLS | IN_PROGRESS) != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    if call.output == 0 {
        return STATUS_SUCCESS;
    }
    if call.out_len < call.in_len {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let aead = chacha20poly1305::ChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(&key.secret));
    let nonce = chacha20poly1305::Nonce::from_slice(&info.nonce);
    let mut data = bytes_at(memory,call.input, call.in_len);
    if call.decrypt {
        let tag = bytes_at(memory,info.tag.0, 16);
        if aead.decrypt_in_place_detached(nonce, &info.aad, &mut data, chacha20poly1305::Tag::from_slice(&tag)).is_err() {
            return STATUS_AUTH_TAG_MISMATCH;
        }
        let _ = memory.write_bytes_at(call.output, &data);
        return STATUS_SUCCESS;
    }
    match aead.encrypt_in_place_detached(nonce, &info.aad, &mut data) {
        Ok(tag) => {
            let _ = memory.write_bytes_at(call.output, &data);
            let _ = memory.write_bytes_at(info.tag.0, &tag);
            STATUS_SUCCESS
        }
        Err(_) => STATUS_INVALID_PARAMETER,
    }
}

#[cfg(test)]
#[path = "cng_crypt_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "cng_crypt/high_tests.rs"]
mod high_tests;
