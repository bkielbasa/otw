#!/usr/bin/env python3
"""A small MAR (Mozilla ARchive, Firefox's update format) signed by a test
key, for the CryptoAPI tests of #148. Needs openssl.

    python3 mkmar.py OUT_DIR

writes OUT_DIR/test-mar.der (the test signer's certificate) and
OUT_DIR/signed.mar. The private key is made in a temporary folder and
thrown away: nothing here can sign anything else.

The MAR is laid out as Mozilla's libmar writes a signed one:

    "MAR1", offset of the index (u32), size of the file (u64),
    number of signatures (u32),
    per signature: algorithm (u32, 2 = RSA-PKCS1-SHA384), length (u32), bytes,
    number of additional blocks (u32), per block: size (u32), id (u32), data,
    the files' contents,
    the index: its size (u32), per file: offset, length, flags (u32), name\\0.

All numbers big-endian. The signature is over the whole file with the
signatures' bytes left out (mar_verify.c), in big-endian byte order as
openssl gives it; the updater reverses it for CryptVerifySignature.
"""
import os
import struct
import subprocess
import sys
import tempfile

SIGNATURE_BYTES = 512  # RSA-4096, as Mozilla's release keys
SIGNATURE_AT = 28  # after the header (20 bytes), the algorithm and the length


def mar(files, signature=b"\0" * SIGNATURE_BYTES):
    product = b"otw-test-channel\x00" + b"1.0\x00"
    product_block = struct.pack(">II", 8 + len(product), 1) + product
    head_size = 20 + 8 + len(signature) + 4 + len(product_block)
    body = b""
    index = b""
    for name, data in files:
        index += struct.pack(">III", head_size + len(body), len(data), 0o644) + name + b"\x00"
        body += data
    index_at = head_size + len(body)
    total = index_at + 4 + len(index)
    out = b"MAR1" + struct.pack(">IQI", index_at, total, 1)
    out += struct.pack(">II", 2, len(signature)) + signature
    out += struct.pack(">I", 1) + product_block + body
    out += struct.pack(">I", len(index)) + index
    assert len(out) == total
    return out


def main():
    out_dir = sys.argv[1]
    files = [
        (b"updatev3.manifest", b"type \"partial\"\nadd \"otw-test.txt\"\n"),
        (b"otw-test.txt", b"A file of OTW's test update (#148).\n" * 4),
    ]
    with tempfile.TemporaryDirectory() as scratch:
        key = os.path.join(scratch, "key.pem")
        cert = os.path.join(out_dir, "test-mar.der")
        subprocess.run(["openssl", "genrsa", "-out", key, "4096"], check=True, capture_output=True)
        subprocess.run(
            ["openssl", "req", "-x509", "-new", "-key", key, "-subj", "/O=OTW Test/CN=OTW Test MAR Signer",
             "-sha384", "-days", "7300", "-outform", "DER", "-out", cert],
            check=True,
        )
        unsigned = mar(files)
        stripped = unsigned[:SIGNATURE_AT] + unsigned[SIGNATURE_AT + SIGNATURE_BYTES:]
        message = os.path.join(scratch, "message")
        with open(message, "wb") as f:
            f.write(stripped)
        signature = subprocess.run(
            ["openssl", "dgst", "-sha384", "-sign", key, message], check=True, capture_output=True
        ).stdout
        assert len(signature) == SIGNATURE_BYTES
        with open(os.path.join(out_dir, "signed.mar"), "wb") as f:
            f.write(mar(files, signature))


if __name__ == "__main__":
    main()
