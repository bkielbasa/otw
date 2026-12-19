"""A real SMB2 exchange with Windows' own server (#479), for OTW's unit
tests of its SMB2 client: every request and response in hex.

A minimal client of its own, written from Microsoft's open specifications
([MS-SMB2], [MS-NLMP], [MS-SPNG]; RFC 4178 and NIST SP800-108), connects
to 127.0.0.1:445 and logs on as the throwaway local account `smb479u`
that smb479.yml makes on the runner. Its random numbers are fixed (client
challenge 0102030405060708, exported session key 0x11 x 16), so a test can
recompute the NTLM messages, the session key and every signature from the
bytes printed here.

    python smb479.py wire PASSWORD > out/smb479-wire.txt
    python smb479.py cmd PASSWORD > out/smb479-cmd.txt

`cmd` instead runs CMD's pushd and popd and `net use` on the share and
prints what each printed, byte for byte, and its ERRORLEVEL.

Two sessions: one offering SMB 2.1 alone (HMAC-SHA256 signatures), one
offering 2.0.2, 2.1, 3.0 and 3.0.2 (AES-128-CMAC, keys from the KDF).
Then an anonymous, a guest and a wrong-password logon (their statuses).
AES-CMAC is the `cryptography` package's (pip install cryptography).
"""

import hashlib
import hmac
import os
import socket
import struct
import subprocess
import sys

MODE = sys.argv[1] if len(sys.argv) > 1 else "wire"
PASSWORD = sys.argv[2] if len(sys.argv) > 2 else "Smb479-Throwaway-Pw1!"
USER = "smb479u"
DOMAIN = os.environ.get("COMPUTERNAME", "")
WORKSTATION = "OTWPROBE"
CLIENT_CHALLENGE = bytes(range(1, 9))
EXPORTED_KEY = b"\x11" * 16
CLIENT_GUID = bytes(range(0x40, 0x50))
TIME = 0x01DB_0000_0000_0000  # unused when the server sends a timestamp

NAMES = {0: "NEGOTIATE", 1: "SESSION_SETUP", 2: "LOGOFF", 3: "TREE_CONNECT", 4: "TREE_DISCONNECT", 5: "CREATE", 6: "CLOSE", 8: "READ", 9: "WRITE", 0x0E: "QUERY_DIRECTORY", 0x10: "QUERY_INFO", 0x11: "SET_INFO"}


# ── NTLM (MS-NLMP) ──

def md4(data):
    def f(x, y, z): return (x & y) | (~x & z)
    def g(x, y, z): return (x & y) | (x & z) | (y & z)
    def h(x, y, z): return x ^ y ^ z
    def rol(v, s): v &= 0xFFFFFFFF; return ((v << s) | (v >> (32 - s))) & 0xFFFFFFFF
    msg = data + b"\x80" + b"\x00" * ((55 - len(data)) % 64) + struct.pack("<Q", len(data) * 8)
    a, b, c, d = 0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476
    for i in range(0, len(msg), 64):
        x = struct.unpack("<16I", msg[i:i + 64])
        aa, bb, cc, dd = a, b, c, d
        for k in range(16):
            s = (3, 7, 11, 19)[k % 4]
            if k % 4 == 0: a = rol(a + f(b, c, d) + x[k], s)
            elif k % 4 == 1: d = rol(d + f(a, b, c) + x[k], s)
            elif k % 4 == 2: c = rol(c + f(d, a, b) + x[k], s)
            else: b = rol(b + f(c, d, a) + x[k], s)
        for j, k in enumerate((0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15)):
            s = (3, 5, 9, 13)[j % 4]
            v = x[k] + 0x5A827999
            if j % 4 == 0: a = rol(a + g(b, c, d) + v, s)
            elif j % 4 == 1: d = rol(d + g(a, b, c) + v, s)
            elif j % 4 == 2: c = rol(c + g(d, a, b) + v, s)
            else: b = rol(b + g(c, d, a) + v, s)
        for j, k in enumerate((0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15)):
            s = (3, 9, 11, 15)[j % 4]
            v = x[k] + 0x6ED9EBA1
            if j % 4 == 0: a = rol(a + h(b, c, d) + v, s)
            elif j % 4 == 1: d = rol(d + h(a, b, c) + v, s)
            elif j % 4 == 2: c = rol(c + h(d, a, b) + v, s)
            else: b = rol(b + h(c, d, a) + v, s)
        a, b, c, d = (a + aa) & 0xFFFFFFFF, (b + bb) & 0xFFFFFFFF, (c + cc) & 0xFFFFFFFF, (d + dd) & 0xFFFFFFFF
    return struct.pack("<4I", a, b, c, d)


def hmac_md5(key, *parts):
    return hmac.new(key, b"".join(parts), hashlib.md5).digest()


def rc4(key, data):
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) & 0xFF
        s[i], s[j] = s[j], s[i]
    i = j = 0
    out = bytearray()
    for byte in data:
        i = (i + 1) & 0xFF
        j = (j + s[i]) & 0xFF
        s[i], s[j] = s[j], s[i]
        out.append(byte ^ s[(s[i] + s[j]) & 0xFF])
    return bytes(out)


def u16(text):
    return text.encode("utf-16-le")


NEGOTIATE_FLAGS = 0xE2088297
VERSION = bytes([10, 0, 0xF4, 0x65, 0, 0, 0, 0x0F])


def ntlm_negotiate():
    return b"NTLMSSP\0" + struct.pack("<II", 1, NEGOTIATE_FLAGS) + b"\0" * 16 + VERSION


def ntlm_field(msg, at):
    length, _, offset = struct.unpack_from("<HHI", msg, at)
    return msg[offset:offset + length]


def av_pairs(info):
    pairs, at = [], 0
    while at + 4 <= len(info):
        ident, length = struct.unpack_from("<HH", info, at)
        if ident == 0:
            break
        pairs.append((ident, info[at + 4:at + 4 + length]))
        at += 4 + length
    return pairs


def ntlm_authenticate(negotiate, challenge, user, domain, password, anonymous=False):
    # anonymous: True (LM response Z(1), MS-NLMP 3.1.5.1.2) or "empty" (no LM response)
    """The AUTHENTICATE message and the exported session key (None for
    an anonymous one)."""
    flags = struct.unpack_from("<I", challenge, 20)[0]
    server_challenge = challenge[24:32]
    info = ntlm_field(challenge, 40)
    if anonymous:
        keep = NEGOTIATE_FLAGS if anonymous == "keyexch" else NEGOTIATE_FLAGS & ~0x40000000
        flags = (flags & keep) | 0x800 | 0x00800000
        fields = [b"" if anonymous == "empty" else b"\0", b"", b"", b"", u16(WORKSTATION), b""]
        key = None
    else:
        flags = (flags & NEGOTIATE_FLAGS) | (flags & 0x00800000)
        pairs = av_pairs(info)
        stamp = [v for i, v in pairs if i == 7]
        out = b""
        for ident, value in pairs:
            if ident != 6:
                out += struct.pack("<HH", ident, len(value)) + value
        if stamp:
            out += struct.pack("<HHI", 6, 4, 2)
        out += struct.pack("<HH", 10, 16) + b"\0" * 16
        target = u16("cifs/localhost")
        out += struct.pack("<HH", 9, len(target)) + target + b"\0\0\0\0"
        nt_hash = md4(u16(password))
        response_key = hmac_md5(nt_hash, u16(user.upper()), u16(domain))
        blob = b"\x01\x01\0\0\0\0\0\0" + (stamp[0] if stamp else struct.pack("<Q", TIME)) + CLIENT_CHALLENGE + b"\0" * 4 + out + b"\0" * 4
        proof = hmac_md5(response_key, server_challenge, blob)
        base = hmac_md5(response_key, proof)
        fields = [b"\0" * 24, proof + blob, u16(domain), u16(user), u16(WORKSTATION), rc4(base, EXPORTED_KEY)]
        key = EXPORTED_KEY
    header = 88
    offsets, at = [0] * 6, header
    for i in (2, 3, 4, 0, 1, 5):
        offsets[i] = at
        at += len(fields[i])
    m = bytearray(b"NTLMSSP\0" + struct.pack("<I", 3))
    for value, offset in zip(fields, offsets):
        m += struct.pack("<HHI", len(value), len(value), offset)
    m += struct.pack("<I", flags) + VERSION + b"\0" * 16
    for i in (2, 3, 4, 0, 1, 5):
        m += fields[i]
    if key:
        m[72:88] = hmac_md5(key, negotiate, challenge, bytes(m))
    return bytes(m), key, flags


def ntlm_sign(key, flags, message, sequence=0):
    signing = hashlib.md5(key + b"session key to client-to-server signing key magic constant\0").digest()
    sealing = hashlib.md5(key + b"session key to client-to-server sealing key magic constant\0").digest()
    seq = struct.pack("<I", sequence)
    checksum = hmac_md5(signing, seq, message)[:8]
    if flags & 0x40000000:
        checksum = rc4(sealing, checksum)
    return struct.pack("<I", 1) + checksum + seq


# ── SPNEGO (RFC 4178) ──

def der(tag, content):
    n = len(content)
    if n < 0x80:
        length = bytes([n])
    elif n < 0x100:
        length = bytes([0x81, n])
    else:
        length = bytes([0x82, n >> 8, n & 0xFF])
    return bytes([tag]) + length + content


NTLM_OID = bytes.fromhex("2b06010401823702020a")
MECH_TYPES = der(0x30, der(0x06, NTLM_OID))


def spnego_init(token):
    init = der(0xA0, MECH_TYPES) + der(0xA2, der(0x04, token))
    return der(0x60, der(0x06, bytes.fromhex("2b0601050502")) + der(0xA0, der(0x30, init)))


def spnego_response(token, mic):
    fields = der(0xA0, der(0x0A, b"\x01")) + der(0xA2, der(0x04, token))
    if mic:
        fields += der(0xA3, der(0x04, mic))
    return der(0xA1, der(0x30, fields))


def der_element(data):
    tag, first = data[0], data[1]
    if first < 0x80:
        length, at = first, 2
    else:
        count = first & 0x7F
        length, at = int.from_bytes(data[2:2 + count], "big"), 2 + count
    return tag, data[at:at + length], data[at + length:]


def spnego_parse(data):
    out = {}
    _, content, _ = der_element(data)
    _, fields, _ = der_element(content)
    while fields:
        tag, field, fields = der_element(fields)
        _, value, _ = der_element(field)
        out[tag] = value
    return out


# ── SMB2 ([MS-SMB2]) ──

def kdf(key, label, context):
    return hmac.new(key, struct.pack(">I", 1) + label + b"\0" + context + struct.pack(">I", 128), hashlib.sha256).digest()[:16]


def aes_cmac(key, data):
    from cryptography.hazmat.primitives import cmac
    from cryptography.hazmat.primitives.ciphers import algorithms
    c = cmac.CMAC(algorithms.AES(key))
    c.update(data)
    return c.finalize()


CONNECTIONS = [0]


class Smb:
    def __init__(self, label, dialects):
        # A ClientGuid of its own per connection: a 3.x server ties the
        # connections of one ClientGuid together.
        CONNECTIONS[0] += 1
        self.client_guid = CLIENT_GUID[:15] + bytes([CONNECTIONS[0]])
        self.label = label
        self.dialects = dialects
        self.sock = socket.create_connection(("127.0.0.1", 445), timeout=30)
        self.message_id = 0
        self.session_id = 0
        self.tree_id = 0
        self.signing_key = None
        self.dialect = 0

    def out(self, text):
        print(f"[{self.label}] {text}", flush=True)

    def sign(self, message):
        message = bytearray(message)
        message[48:64] = b"\0" * 16
        if self.dialect >= 0x300:
            return aes_cmac(self.signing_key, bytes(message))[:16]
        return hmac.new(self.signing_key, bytes(message), hashlib.sha256).digest()[:16]

    def receive(self):
        head = b""
        while len(head) < 4:
            head += self.sock.recv(4 - len(head))
        length = int.from_bytes(head[1:4], "big")
        data = b""
        while len(data) < length:
            chunk = self.sock.recv(length - len(data))
            if not chunk:
                raise EOFError
            data += chunk
        return data

    def request(self, command, body, name=None, sign=True, charge=None, tree=None):
        name = name or NAMES[command]
        if charge is None:
            charge = 0 if command == 0 or self.dialect == 0x202 else 1
        flags = 0
        tree_id = self.tree_id if tree is None else tree
        header = b"\xfeSMB" + struct.pack("<HHIHHIIQIIQ", 64, charge, 0, command, 64, flags, 0, self.message_id, 0xFEFF, tree_id, self.session_id) + b"\0" * 16
        message = bytearray(header + body)
        if sign and self.signing_key:
            message[16:20] = struct.pack("<I", 8)
            message[48:64] = self.sign(message)
        self.message_id += max(charge, 1)
        message = bytes(message)
        self.out(f">> {name} {message.hex()}")
        self.sock.sendall(len(message).to_bytes(4, "big") + message)
        while True:
            response = self.receive()
            status = struct.unpack_from("<I", response, 8)[0]
            rflags = struct.unpack_from("<I", response, 16)[0]
            self.out(f"<< {name} {response.hex()}")
            if status == 0x103 and rflags & 2:
                self.out(f"   interim STATUS_PENDING")
                continue
            break
        credits = struct.unpack_from("<H", response, 14)[0]
        signed = bool(rflags & 8)
        note = f"   status={status:08x} credits={credits} flags={rflags:08x} charge={struct.unpack_from('<H', response, 6)[0]}"
        if signed and self.signing_key:
            ok = self.sign(response) == response[48:64]
            note += f" signature {'OK' if ok else 'BAD'}"
        elif signed:
            note += " signed (no key yet)"
        self.out(note)
        return status, response

    def negotiate(self):
        body = struct.pack("<HHHHI", 36, len(self.dialects), 1, 0, 0) + self.client_guid + b"\0" * 8
        body += b"".join(struct.pack("<H", d) for d in self.dialects)
        status, r = self.request(0, body)
        (size, mode, dialect, _, ) = struct.unpack_from("<HHHH", r, 64)
        guid = r[72:88]
        caps, transact, read, write = struct.unpack_from("<IIII", r, 88)
        system, start, sec_off, sec_len = struct.unpack_from("<QQHH", r, 104)
        self.dialect = dialect
        self.out(f"   negotiate: dialect={dialect:04x} SecurityMode={mode} Capabilities={caps:08x} MaxTransact={transact} MaxRead={read} MaxWrite={write} ServerGuid={guid.hex()} SystemTime={system} SecurityBuffer={r[sec_off:sec_off + sec_len].hex()}")
        return mode

    def session_setup(self, token, previous=0):
        body = struct.pack("<HBBIIHHQ", 25, 0, 1, 0, 0, 88, len(token), previous) + token
        status, r = self.request(1, body, sign=False)
        if self.session_id == 0:
            self.session_id = struct.unpack_from("<Q", r, 40)[0]
        size, session_flags, off, length = struct.unpack_from("<HHHH", r, 64)
        return status, session_flags, r[off:off + length], r

    def logon(self, user, password, anonymous=False):
        negotiate = ntlm_negotiate()
        status, flags, token, _ = self.session_setup(spnego_init(negotiate))
        self.out(f"   session setup 1: status={status:08x} SessionId={self.session_id:016x}")
        if status != 0xC0000016:
            return status, None
        challenge = spnego_parse(token).get(0xA2)
        self.out(f"   NTLM CHALLENGE {challenge.hex()}")
        auth, key, auth_flags = ntlm_authenticate(negotiate, challenge, user, DOMAIN, password, anonymous)
        self.out(f"   NTLM AUTHENTICATE {auth.hex()}")
        mic = ntlm_sign(key, auth_flags, MECH_TYPES) if key else None
        if key:
            self.signing_key = kdf(key, b"SMB2AESCMAC\0", b"SmbSign\0") if self.dialect >= 0x300 else key
            self.out(f"   session key {key.hex()} signing key {self.signing_key.hex()}")
        status, session_flags, token, r = self.session_setup(spnego_response(auth, mic))
        self.out(f"   session setup 2: status={status:08x} SessionFlags={session_flags} token={token.hex()}")
        if token:
            parsed = spnego_parse(token)
            self.out(f"   server NegTokenResp: " + " ".join(f"{t:02x}={v.hex()}" for t, v in parsed.items()))
        return status, session_flags

    def tree_connect(self, path):
        name = u16(path)
        status, r = self.request(3, struct.pack("<HHHH", 9, 0, 72, len(name)) + name, f"TREE_CONNECT {path}", tree=0)
        if status == 0:
            share_type, _, share_flags, caps, access = struct.unpack_from("<BBIII", r, 66)
            self.out(f"   tree: TreeId={struct.unpack_from('<I', r, 36)[0]} ShareType={share_type} ShareFlags={share_flags:08x} Capabilities={caps:08x} MaximalAccess={access:08x}")
            return struct.unpack_from("<I", r, 36)[0]
        return None

    def create(self, path, access, disposition, options, attributes=0, share=7, label=None):
        name = u16(path)
        body = struct.pack("<HBBIQQIIIIIHHII", 57, 0, 0, 2, 0, 0, access, attributes, share, disposition, options, 120, len(name), 0, 0) + (name or b"\0")
        status, r = self.request(5, body, label or f"CREATE {path!r}")
        if status != 0:
            return status, None
        (_, oplock, flags, action, created, accessed, written, changed, alloc, eof, attrs, _) = struct.unpack_from("<HBBIQQQQQQII", r, 64)
        file_id = r[64 + 64:64 + 80]
        self.out(f"   create: action={action} created={created} accessed={accessed} written={written} changed={changed} alloc={alloc} eof={eof} attrs={attrs:08x} FileId={file_id.hex()}")
        return status, file_id

    def close(self, file_id, flags=1):
        return self.request(6, struct.pack("<HHI", 24, flags, 0) + file_id)

    def read(self, file_id, offset, length, label=None):
        charge = 0 if self.dialect == 0x202 else max(1, (length - 1) // 65536 + 1)
        body = struct.pack("<HBBIQ", 49, 0x50, 0, length, offset) + file_id + struct.pack("<IIIHH", 0, 0, 0, 0, 0) + b"\0"
        status, r = self.request(8, body, label or "READ", charge=charge)
        if status == 0:
            off, _, length, remaining = struct.unpack_from("<BBII", r, 66)
            data = r[off:off + length]
            self.out(f"   read: DataOffset={off} DataLength={length} DataRemaining={remaining} data[:64]={data[:64]!r}")
            return status, data
        return status, None

    def write(self, file_id, offset, data):
        body = struct.pack("<HHIQ", 49, 112, len(data), offset) + file_id + struct.pack("<IIHHI", 0, 0, 0, 0, 0) + data
        status, r = self.request(9, body)
        if status == 0:
            self.out(f"   write: Count={struct.unpack_from('<I', r, 68)[0]}")
        return status

    def query_directory(self, file_id, klass, pattern, flags=0, room=65536):
        name = u16(pattern)
        body = struct.pack("<HBBI", 33, klass, flags, 0) + file_id + struct.pack("<HHI", 96, len(name), room) + name
        status, r = self.request(0x0E, body, f"QUERY_DIRECTORY class={klass} flags={flags}")
        if status == 0:
            off, length = struct.unpack_from("<HI", r, 66)
            data, at = r[off:off + length], 0
            while True:
                nxt, index = struct.unpack_from("<II", data, at)
                created, accessed, written, changed, eof, alloc, attrs, name_len = struct.unpack_from("<QQQQQQII", data, at + 8)
                name_at = at + (104 if klass == 0x25 else 64)
                entry_name = data[name_at:name_at + name_len].decode("utf-16-le")
                extra = ""
                if klass == 0x25:
                    ea, short_len = struct.unpack_from("<IB", data, at + 64)
                    short = data[at + 70:at + 70 + short_len].decode("utf-16-le")
                    file_id_entry = struct.unpack_from("<Q", data, at + 96)[0]
                    extra = f" short={short!r} FileId={file_id_entry:016x} ea={ea}"
                self.out(f"   entry: {entry_name!r} attrs={attrs:08x} eof={eof} alloc={alloc} index={index} written={written}{extra}")
                if nxt == 0:
                    break
                at += nxt
        return status

    def query_info(self, file_id, info_type, klass, room=4096):
        body = struct.pack("<HBBIHHIII", 41, info_type, klass, room, 0, 0, 0, 0, 0) + file_id
        status, r = self.request(0x10, body, f"QUERY_INFO type={info_type} class={klass}")
        if status == 0:
            off, length = struct.unpack_from("<HI", r, 66)
            self.out(f"   info: {r[off:off + length].hex()}")
        return status

    def set_info(self, file_id, klass, data, label):
        body = struct.pack("<HBBIHHI", 33, 1, klass, len(data), 96, 0, 0) + file_id + data
        return self.request(0x11, body, label)[0]


def session(label, dialects):
    print(f"==== session {label}: dialects {[hex(d) for d in dialects]}", flush=True)
    smb = Smb(label, dialects)
    smb.negotiate()
    status, flags = smb.logon(USER, PASSWORD)
    if status != 0:
        return
    for path in ("\\\\localhost\\IPC$", "\\\\localhost\\nosuch"):
        smb.tree_connect(path)
    smb.tree_id = smb.tree_connect("\\\\localhost\\smb479")
    # The share's root.
    status, root = smb.create("", 0x00100081, 1, 1)
    if root:
        smb.query_directory(root, 0x25, "*")
        smb.query_directory(root, 0x25, "*")
        smb.query_directory(root, 0x01, "*", flags=1)
        smb.query_directory(root, 0x25, "*.txt", flags=0x10)
        smb.query_directory(root, 0x25, "nosuch*", flags=1)
        for klass in (1, 3, 4, 5, 7):
            smb.query_info(root, 2, klass)
        smb.query_info(root, 1, 4)
        smb.close(root)
    # A file read.
    status, f = smb.create("hello.txt", 0x00120089, 1, 0x40)
    if f:
        for klass in (4, 5, 18, 34):
            smb.query_info(f, 1, klass)
        smb.read(f, 0, 65536)
        smb.read(f, 1000, 16, "READ past the end")
        smb.close(f)
    status, f = smb.create("big.bin", 0x00120089, 1, 0x40)
    if f:
        smb.read(f, 65536, 65536)
        smb.read(f, 0, 131072, "READ 128 KiB")
        smb.close(f, 0)
    status, f = smb.create("sub\\inner.txt", 0x00120089, 1, 0x40)
    if f:
        smb.read(f, 0, 4096)
        smb.close(f)
    smb.create("missing.txt", 0x00120089, 1, 0x40)
    smb.create("sub\\missing\\x.txt", 0x00120089, 1, 0x40)
    smb.create("sub", 0x00120089, 1, 0x40, label="CREATE 'sub' as a file")
    smb.create("hello.txt", 0x00100081, 1, 1, label="CREATE 'hello.txt' as a directory")
    # A file written, renamed and deleted.
    status, f = smb.create("probe479.txt", 0xC0010000, 2, 0x40, attributes=0x80)
    if f:
        smb.write(f, 0, b"written by probe\r\n")
        smb.query_info(f, 1, 5)
        name = u16("probe479-renamed.txt")
        smb.set_info(f, 10, struct.pack("<B7xQI", 0, 0, len(name)) + name, "SET_INFO rename")
        smb.query_info(f, 1, 18)
        smb.set_info(f, 13, b"\x01", "SET_INFO delete")
        smb.close(f)
    smb.create("probe479-renamed.txt", 0x00120089, 1, 0x40, label="CREATE the deleted file")
    smb.create("hello.txt", 0xC0010000, 2, 0x40, label="CREATE 'hello.txt' FILE_CREATE")
    # A directory made and deleted.
    status, d = smb.create("probe479dir", 0x00110080, 2, 1, label="CREATE directory")
    if d:
        smb.create("probe479dir", 0x00110080, 2, 1, label="CREATE directory again")
        smb.set_info(d, 13, b"\x01", "SET_INFO delete directory")
        smb.close(d)
    smb.request(4, struct.pack("<HH", 4, 0))
    smb.request(2, struct.pack("<HH", 4, 0), tree=0)
    smb.sock.close()


def failed_logon(label, user, password, anonymous=False):
    print(f"==== logon {label}", flush=True)
    smb = Smb(label, [0x0202, 0x0210, 0x0300, 0x0302])
    smb.negotiate()
    status, flags = smb.logon(user, password, anonymous)
    smb.out(f"   result: status={status:08x} SessionFlags={flags}")
    if status == 0:
        smb.tree_id = smb.tree_connect("\\\\localhost\\smb479") or 0
        smb.tree_connect("\\\\localhost\\IPC$")
    smb.sock.close()


def main():
    print(f"domain {DOMAIN!r} user {USER!r} password {PASSWORD!r} client challenge {CLIENT_CHALLENGE.hex()} exported session key {EXPORTED_KEY.hex()}", flush=True)
    for label, dialects in (("smb21", [0x0210]), ("smb302", [0x0202, 0x0210, 0x0300, 0x0302])):
        try:
            session(label, dialects)
        except Exception as error:  # keep going: the other runs still say something
            print(f"!! {label}: {error!r}", flush=True)
    for label, user, password, anonymous in (("anonymous", "", "", True), ("anonymous-empty", "", "", "empty"), ("anonymous-keyexch", "", "", "keyexch"), ("guest", "guest", "", False), ("wrong-password", USER, "wrong-password", False)):
        try:
            failed_logon(label, user, password, anonymous)
        except Exception as error:
            print(f"!! {label}: {error!r}", flush=True)


# ── CMD and NET ──

COMMANDS = [
    "net use",
    "pushd \\\\localhost\\smb479 & cd & dir /b & popd & cd",
    "pushd \\\\localhost\\smb479\\sub & cd & dir /b & popd & cd",
    "pushd \\\\localhost\\smb479 & pushd \\\\localhost\\smb479\\sub & cd & popd & cd & popd & cd",
    "pushd \\\\localhost\\nosuch",
    "pushd \\\\localhost\\smb479\\nosuchdir & cd",
    "cd /d \\\\localhost\\smb479",
    "dir \\\\localhost\\smb479",
    "type \\\\localhost\\smb479\\hello.txt",
    "net use Z: \\\\localhost\\smb479 PASSWORD /user:smb479u",
    "pushd \\\\localhost\\smb479 & cd & popd",
    "net use",
    "net use Z:",
    "net use Y: \\\\localhost\\smb479 PASSWORD /user:smb479u",
    "net use",
    "net use Y: /delete",
    "net use Y: /delete",
    "net use Y: \\\\localhost\\nosuch",
    "net use Q: \\\\localhost\\smb479 wrong-password /user:smb479u",
    "net use * \\\\localhost\\smb479",
    "net use",
    "net use \\\\localhost\\smb479 /delete",
    "net use * /delete /y",
    "net use",
    "net use Z: /delete",
    "pushd \\\\smb479-nosuchhost\\x",
    "net use Y: \\\\smb479-nosuchhost\\x",
]


def run_commands():
    # Each command's parts on lines of their own in a batch file, each
    # followed by its ERRORLEVEL (echo leaves it as it is).
    script = os.path.join(os.environ.get("TEMP", "."), "smb479.cmd")
    for command in COMMANDS:
        parts = command.replace("PASSWORD", PASSWORD).split(" & ")
        with open(script, "w", newline="\r\n") as f:
            f.write("@echo off\n" + "".join(f"{part}\necho [EL=%ERRORLEVEL%]\n" for part in parts))
        print(f"$ {command}", flush=True)
        try:
            done = subprocess.run(["cmd", "/d", "/c", script], input=b"", capture_output=True, timeout=180, cwd="C:\\")
            print(f"  stdout {done.stdout!r}")
            print(f"  stderr {done.stderr!r}")
            print(f"  exit {done.returncode}", flush=True)
        except subprocess.TimeoutExpired as error:
            print(f"  timeout; stdout {error.stdout!r} stderr {error.stderr!r}", flush=True)


if MODE == "cmd":
    run_commands()
else:
    main()
