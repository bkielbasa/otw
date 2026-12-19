#!/usr/bin/env python3
"""Write a release's update manifest (otw-update.json) and its Ed25519
signature (otw-update.json.sig: the 64 signature bytes), as OTW reads them
(crates/otw-fs/src/update/manifest.rs).

  make-update-manifest.py --release v0.2.0 --key signing.pem --out dist \
      [--manifest-name otw-update.json] \
      [--notes-file notes.md] [--notes-url URL] [--published 2026-12-01T10:00:00Z] \
      --part kernel OTW 0.2.0 path/to/otw-kernel.efi path/to/otw-kernel.sym \
      --part app-center "App Center" 0.1.0 path/to/app-center.exe path/to/libunwind.dll

Each file is a release asset of its own name (its base name), or
`path/to/asset:installed-name` when the release asset carries an
architecture suffix (for example `dist/app-center-aarch64.exe:app-center.exe`
in `otw-update-aarch64.json`). The key is an Ed25519 private key in PEM
(openssl genpkey -algorithm ed25519); the signature is made with openssl.
The manifest is written to --out, which should be where the assets are.

The kernel part may carry the kernel's symbol file (`*.sym`, from
`otw-disk symbols MAP OUT`), which OTW installs with the kernel so that its
crash screen names the stack (#486). It must be the kernel's own (its
`OTW-SYMBOLS` timestamp is the kernel image's TimeDateStamp), and it comes
after the kernel: an OTW from before #486 stages the part's first file.
"""
import argparse
import datetime
import hashlib
import json
import os
import re
import subprocess
import sys

SAFE = re.compile(r"^[A-Za-z0-9_][A-Za-z0-9._-]{0,63}$")
VERSION = re.compile(r"^v?\d+(\.\d+){0,3}(-[0-9A-Za-z.]+)?(\+[0-9A-Za-z.]+)?$")
MAX_FILE = 64 << 20
MAX_NOTES = 1500


def summary(text):
    """The start of the release notes: their first lines, briefly."""
    lines = []
    for line in text.replace("\r\n", "\n").split("\n"):
        # Markdown headings read as plain lines.
        line = re.sub(r"^#+\s*", "", line.rstrip())
        if not line and (not lines or not lines[-1]):
            continue
        lines.append(line)
        if len(lines) >= 16:
            break
    out = "\n".join(lines).strip()
    if len(out) > MAX_NOTES:
        out = out[: MAX_NOTES - 1].rstrip() + "…"
    return out


def describe(spec):
    install_as = None
    path = spec
    if ":" in spec and not os.path.exists(spec):
        path, install_as = spec.rsplit(":", 1)
    data = open(path, "rb").read()
    if len(data) > MAX_FILE:
        sys.exit(f"{path} is bigger than OTW takes ({len(data)} bytes)")
    name = os.path.basename(path)
    entry = {"name": name}
    if install_as and install_as != name:
        entry["as"] = install_as
    entry["size"] = len(data)
    entry["sha256"] = hashlib.sha256(data).hexdigest()
    return entry


def pe_timestamp(path):
    """The COFF TimeDateStamp of a PE image, or None."""
    data = open(path, "rb").read(4096)
    if data[:2] != b"MZ" or len(data) < 0x40:
        return None
    at = int.from_bytes(data[0x3C:0x40], "little")
    if data[at:at + 4] != b"PE\0\0":
        return None
    return int.from_bytes(data[at + 8:at + 12], "little")


def symbols_timestamp(path):
    """The build a symbol file is for (its `OTW-SYMBOLS <hex>` line), or None."""
    first = open(path, "rb").readline().decode("ascii", "replace").strip()
    if not first.startswith("OTW-SYMBOLS "):
        return None
    try:
        return int(first[len("OTW-SYMBOLS "):], 16)
    except ValueError:
        return None


def check_symbols(part_id, files):
    """A part's symbol files are its kernel's, and come after it."""
    paths = [f.rsplit(":", 1)[0] if ":" in f and not os.path.exists(f) else f for f in files]
    symbol_files = [p for p in paths if p.lower().endswith(".sym")]
    if not symbol_files:
        return
    if paths[0].lower().endswith(".sym"):
        sys.exit(f"part {part_id}: the kernel comes before its symbol file")
    kernel = pe_timestamp(paths[0])
    for path in symbol_files:
        built = symbols_timestamp(path)
        if built is None:
            sys.exit(f"{path} is not a symbol file")
        if kernel != built:
            kernel_text = "not a PE image" if kernel is None else f"build {kernel:08x}"
            sys.exit(f"{path} is build {built:08x}'s symbol file, but {paths[0]} is {kernel_text}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--release", required=True, help="the release's tag, v0.2.0")
    parser.add_argument("--key", required=True, help="the Ed25519 private key (PEM)")
    parser.add_argument("--out", required=True, help="where to write the manifest and .sig")
    parser.add_argument("--manifest-name", default="otw-update.json", help="manifest asset name (default otw-update.json)")
    parser.add_argument("--notes-file", help="the release notes (their start goes in the manifest)")
    parser.add_argument("--notes-url", help="where the release notes are")
    parser.add_argument("--published", help="when (ISO 8601, UTC); now by default")
    parser.add_argument("--part", nargs="+", action="append", required=True, metavar="ID NAME VERSION FILE", help="a part and its files")
    args = parser.parse_args()

    if not SAFE.match(args.release):
        sys.exit(f"bad release name {args.release!r}")
    if not SAFE.match(args.manifest_name) or not args.manifest_name.endswith(".json"):
        sys.exit(f"bad manifest name {args.manifest_name!r}")
    parts = []
    names = set()
    for spec in args.part:
        if len(spec) < 4:
            sys.exit(f"--part needs ID NAME VERSION and files: {spec}")
        part_id, name, version, files = spec[0], spec[1], spec[2], spec[3:]
        if not VERSION.match(version):
            sys.exit(f"part {part_id}: bad version {version!r}")
        check_symbols(part_id, files)
        described = [describe(f) for f in files]
        installed_in_part = set()
        for f in described:
            if not SAFE.match(f["name"]):
                sys.exit(f"bad file name {f['name']!r}")
            if f["name"].lower() in names:
                sys.exit(f"two files named {f['name']}")
            names.add(f["name"].lower())
            target = f.get("as", f["name"])
            if not SAFE.match(target):
                sys.exit(f"bad target file name {target!r}")
            if target.lower() in installed_in_part:
                sys.exit(f"part {part_id}: two files installed as {target}")
            installed_in_part.add(target.lower())
        parts.append({"id": part_id, "name": name, "version": version, "files": described})

    notes = summary(open(args.notes_file, encoding="utf-8").read()) if args.notes_file else ""
    published = args.published or datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    manifest = {
        "format": 1,
        "release": args.release,
        "published": published,
        "notes": notes,
        "notes_url": args.notes_url or "",
        "parts": parts,
    }
    os.makedirs(args.out, exist_ok=True)
    path = os.path.join(args.out, args.manifest_name)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=2, ensure_ascii=False)
        f.write("\n")
    signature = path + ".sig"
    openssl = "openssl"
    try:
        ver = subprocess.check_output([openssl, "version"], text=True)
    except OSError:
        ver = ""
    if ver.startswith("LibreSSL"):
        for candidate in ("/opt/homebrew/opt/openssl@3/bin/openssl", "/usr/local/opt/openssl@3/bin/openssl"):
            if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
                openssl = candidate
                break
    subprocess.run([openssl, "pkeyutl", "-sign", "-inkey", args.key, "-rawin", "-in", path, "-out", signature], check=True)
    if os.path.getsize(signature) != 64:
        sys.exit("the signature is not 64 bytes: is the key an Ed25519 key?")
    print(f"wrote {path} and {signature}")


if __name__ == "__main__":
    main()
