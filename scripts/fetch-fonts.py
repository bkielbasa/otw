#!/usr/bin/env python3
"""Fetch, check and install the fonts of scripts/fonts.manifest.

The installed set is committed in fonts/ (what C:\\WINDOWS\\FONTS gets), so
builds and tests need no network; run this to re-create fonts/ after changing
the manifest, and commit the result.

    scripts/fetch-fonts.py [--dest DIR] [--cache DIR] [--offline]
    scripts/fetch-fonts.py --print-sums

Every source is downloaded once into the cache (OTW_FONT_CACHE, default
~/.cache/otw/fonts) and its SHA-256 compared with the manifest's; a wrong sum
or a failed download stops with an error naming the source. The fonts go to
DIR (default fonts/), their licenses to DIR/LICENSES with an index,
LICENSES/FONTS.TXT. Built from the cache, nothing is downloaded: --offline
(or OTW_FONTS_OFFLINE=1) makes a missing file an error instead of a download.
A file put into the cache by hand, under its URL's last part, is used when its
sum is right.

--print-sums downloads every source and prints its actual sum, for updating
the manifest.
"""

import argparse
import hashlib
import io
import os
import shutil
import sys
import tarfile
import time
import urllib.parse
import urllib.request
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFEST = os.path.join(ROOT, "scripts", "fonts.manifest")


class Error(Exception):
    pass


def parse(path):
    """The manifest: sources by id, fonts and licenses in order."""
    sources, fonts, licenses = {}, [], []
    with open(path, encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            fields = [part.strip() for part in line.split("|")]
            kind, rest = fields[0], fields[1:]
            where = f"{path}:{number}"
            if kind == "source" and len(rest) == 5:
                ident, version, license_id, sha256, url = rest
                if len(sha256) != 64 or any(c not in "0123456789abcdef" for c in sha256):
                    raise Error(f"{where}: {ident}: not a SHA-256: {sha256}")
                if not url.startswith("https://"):
                    raise Error(f"{where}: {ident}: not an https URL: {url}")
                sources[ident] = {"id": ident, "version": version, "license": license_id, "sha256": sha256, "url": url}
            elif kind == "font" and len(rest) == 4:
                fonts.append(dict(zip(("source", "member", "file", "family"), rest)))
            elif kind == "license" and len(rest) == 3:
                licenses.append(dict(zip(("source", "member", "file"), rest)))
            else:
                raise Error(f"{where}: cannot read this line")
    for entry in fonts + licenses:
        if entry["source"] not in sources:
            raise Error(f"{path}: {entry['file']}: no source {entry['source']}")
    return sources, fonts, licenses


def url_name(url):
    return urllib.parse.unquote(url.rsplit("/", 1)[-1]) or "download"


def sha256_of(data):
    return hashlib.sha256(data).hexdigest()


def download(url):
    request = urllib.request.Request(url, headers={"User-Agent": "otw-fetch-fonts"})
    last = None
    for attempt in range(3):
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                return response.read()
        except Exception as error:  # noqa: BLE001 - report any failure
            last = error
            time.sleep(1 + attempt * 2)
    raise Error(f"downloading {url} failed: {last}")


def fetch(source, cache, offline):
    """A source's bytes, from the cache or downloaded into it; checked."""
    name = url_name(source["url"])
    expected = source["sha256"]
    for path in (os.path.join(cache, expected, name), os.path.join(cache, name)):
        if os.path.isfile(path):
            with open(path, "rb") as f:
                data = f.read()
            if sha256_of(data) == expected:
                return data
    if offline:
        raise Error(
            f"{source['id']}: {name} is not in the cache ({cache}) and downloads are off; "
            f"put it at {os.path.join(cache, name)} or run without --offline"
        )
    data = download(source["url"])
    actual = sha256_of(data)
    if actual != expected:
        raise Error(f"{source['id']}: SHA-256 of {source['url']} is {actual}, the manifest has {expected}")
    folder = os.path.join(cache, expected)
    os.makedirs(folder, exist_ok=True)
    temporary = os.path.join(folder, name + ".part")
    with open(temporary, "wb") as f:
        f.write(data)
    os.replace(temporary, os.path.join(folder, name))
    return data


def member(source, data, name):
    """A file of a source: the source itself (`-`) or a member of its archive."""
    if name == "-":
        return data
    archive = url_name(source["url"]).lower()
    try:
        if archive.endswith(".zip"):
            with zipfile.ZipFile(io.BytesIO(data)) as z:
                return z.read(name)
        with tarfile.open(fileobj=io.BytesIO(data)) as t:
            f = t.extractfile(name)
            if f is None:
                raise KeyError(name)
            return f.read()
    except KeyError:
        raise Error(f"{source['id']}: {name} is not in {url_name(source['url'])}") from None
    except (zipfile.BadZipFile, tarfile.TarError) as error:
        raise Error(f"{source['id']}: cannot read {url_name(source['url'])}: {error}") from None


def is_font(data):
    """TrueType outlines, or an OpenType font's CFF ones (`OTTO`, .otf)."""
    return data[:4] in (b"\x00\x01\x00\x00", b"true", b"OTTO")


def license_file(font, licenses):
    """The license of a font: the one whose source id starts as the font's
    (carlito-regular: carlito-license)."""
    group = font["source"].split("-")[0]
    return next(entry["file"] for entry in licenses if entry["source"].split("-")[0] == group)


def install(manifest, dest, cache, offline, quiet):
    sources, fonts, licenses = parse(manifest)
    for font in fonts:
        if not any(entry["source"].split("-")[0] == font["source"].split("-")[0] for entry in licenses):
            raise Error(f"{manifest}: {font['file']} has no license")
    data = {}
    for ident in dict.fromkeys(e["source"] for e in fonts + licenses):
        data[ident] = fetch(sources[ident], cache, offline)
    os.makedirs(dest, exist_ok=True)
    folder = os.path.join(dest, "LICENSES")
    shutil.rmtree(folder, ignore_errors=True)
    os.makedirs(folder)
    total = 0
    for font in fonts:
        bytes_ = member(sources[font["source"]], data[font["source"]], font["member"])
        if not is_font(bytes_):
            raise Error(f"{font['file']}: not a TrueType or OpenType font")
        with open(os.path.join(dest, font["file"]), "wb") as f:
            f.write(bytes_)
        total += len(bytes_)
    for entry in licenses:
        bytes_ = member(sources[entry["source"]], data[entry["source"]], entry["member"])
        with open(os.path.join(folder, entry["file"]), "wb") as f:
            f.write(bytes_)
    index = ["The fonts in C:\\WINDOWS\\FONTS that OTW installs, their sources and licenses.", ""]
    for font in fonts:
        source = sources[font["source"]]
        index.append(f"{font['file']}: {font['family']} {source['version']}, {source['license']} (LICENSES\\{license_file(font, licenses)})")
        index.append(f"    {source['url']}")
    index += [
        "",
        "tahoma.ttf and tahomabd.ttf are Wine's, based on Bitstream Vera Sans: the",
        "Bitstream Vera license is in DejaVu.txt.",
    ]
    with open(os.path.join(folder, "FONTS.TXT"), "w", encoding="utf-8", newline="\r\n") as f:
        f.write("\n".join(index) + "\n")
    if not quiet:
        print(f"{len(fonts)} fonts ({total / 1048576:.1f} MiB) and {len(licenses)} licenses in {dest}")


def print_sums(manifest):
    sources, _, _ = parse(manifest)
    failed = False
    for source in sources.values():
        data = download(source["url"])
        actual = sha256_of(data)
        mark = "" if actual == source["sha256"] else "   <- differs from the manifest"
        failed |= bool(mark)
        print(f"{source['id']:22} {actual}{mark}")
    return 1 if failed else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--manifest", default=MANIFEST)
    parser.add_argument("--dest", default=os.path.join(ROOT, "fonts"))
    parser.add_argument("--cache", default=os.environ.get("OTW_FONT_CACHE") or os.path.join(os.path.expanduser("~"), ".cache", "otw", "fonts"))
    parser.add_argument("--offline", action="store_true", default=os.environ.get("OTW_FONTS_OFFLINE") == "1")
    parser.add_argument("--print-sums", action="store_true")
    parser.add_argument("--quiet", action="store_true")
    args = parser.parse_args()
    try:
        if args.print_sums:
            return print_sums(args.manifest)
        install(args.manifest, args.dest, args.cache, args.offline, args.quiet)
    except (Error, OSError) as error:
        print(f"fetch-fonts: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
