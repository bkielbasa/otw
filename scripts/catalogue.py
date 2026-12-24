#!/usr/bin/env python3
"""OTW's own application catalogue (#1804, docs/app-catalogue.md).

The source is one small TOML file per program in catalogue/programs/: what
OTW says of it (name, publisher, its own short description, homepage,
licence, how it fared on OTW) and where its installers come from (the
winget community manifest it is refreshed from, the architectures and the
installer kind taken). What changes with every release of a program (its
version, installer addresses, SHA-256, switches) is in the generated lock,
catalogue/catalogue.lock.json, refreshed from the community manifests
(github.com/microsoft/winget-pkgs, MIT licence) and reviewed like code.

  catalogue.py refresh [--verify] [--only ID ...]
      Read each program's newest manifest (one listing through GitHub's
      contents API and one raw file per program, a pause between requests;
      GITHUB_TOKEN is sent to GitHub, never to the makers' servers) and
      write the lock. --verify downloads every installer once (streamed,
      at most --max-bytes) and checks its size and SHA-256 itself; without
      it the size is the server's Content-Length and the lock says the
      installer is not verified (an installer verified before, at the same
      address and hash, stays verified).
  catalogue.py check
      Offline: the source files and the lock (ids unique, required fields,
      https addresses, hashes, statuses, every program locked).
  catalogue.py build OUT [--serial N] [--allow-unverified]
      Write OUT/index.json, the repository index of #1803 (format 1), from
      the source and the lock, unsigned. The serial is the later of the
      lock's refresh time and the last commit of catalogue/ (Unix seconds),
      so a later catalogue has a larger one. Installers not verified are
      refused unless --allow-unverified (a development tree).
  catalogue.py sign OUT --key PEM [--name NAME]
      Sign OUT/index.json and write OUT/otw-apps.json with
      scripts/dev-app-repo.sh sign (the same code a developer's repository
      is signed with). Prints the public key: OTW_CATALOGUE_KEY.
  catalogue.py self-test [--write-fixture]
      No network: refresh, check, build and sign against a fake manifest
      tree served on 127.0.0.1, a scratch key in a scratch HOME; then check
      on the real catalogue. The built index is compared with the App
      Center's test fixture (apps/app-center/testdata/otw-catalogue/
      index.json), which its Rust tests read: --write-fixture writes it.

Python 3.11 or later (tomllib), stdlib only; sign needs OpenSSL 3.
"""

import argparse
import datetime
import functools
import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CATALOGUE = ROOT / "catalogue"
PROGRAMS = CATALOGUE / "programs"
LOCK = CATALOGUE / "catalogue.lock.json"
FIXTURE = ROOT / "apps" / "app-center" / "testdata" / "otw-catalogue" / "index.json"
DEV_APP_REPO = ROOT / "scripts" / "dev-app-repo.sh"

WINGET_REPO = "microsoft/winget-pkgs"
WINGET_BRANCH = "master"
API = "https://api.github.com"
RAW = "https://raw.githubusercontent.com"
# A plain name: some download mirrors refuse an agent with an address in it.
USER_AGENT = "otw-catalogue-refresh/1"
NAME = "OTW catalogue"
ATTRIBUTION = (
    "Versions, installer addresses, SHA-256 hashes and switches come from the winget community "
    "manifests, https://github.com/microsoft/winget-pkgs (MIT licence, Copyright (c) Microsoft "
    "Corporation), and each installer was downloaded and checked by OTW; names, descriptions and "
    "statuses are OTW's own. OTW hosts no installers: every address is its maker's."
)

STATUSES = ("works", "works-with-notes", "untested")
KINDS = ("exe", "inno", "nullsoft", "msi", "zip", "portable")
ARCHES = ("x64", "x86", "arm64")
SCOPES = ("user", "machine")
# winget's InstallerType -> the kind the App Center runs (#1803's format).
WINGET_KIND = {
    "nullsoft": "nullsoft",
    "inno": "inno",
    "msi": "msi",
    "wix": "msi",
    "exe": "exe",
    "burn": "exe",
    "zip": "zip",
    "portable": "portable",
}
# Installer fields a manifest may give once for all of its installers.
INHERITED = (
    "InstallerType",
    "Scope",
    "InstallerLocale",
    "ProductCode",
    "AppsAndFeaturesEntries",
    "NestedInstallerType",
    "NestedInstallerFiles",
    "Dependencies",
)
# The App Center's limits (apps/app-center/src/otw_repo.rs).
MAX_INSTALLER = 4 << 30
MAX_NOTES = 600
LIMITS = {"name": 128, "publisher": 128, "description": 4000, "homepage": 500, "license": 200}
PLAIN = re.compile(r"(?!\.)[A-Za-z0-9._+-]{1,128}\Z")
SHA256 = re.compile(r"[0-9a-f]{64}\Z")
OTW_VERSION = re.compile(r"\d+\.\d+(\.\d+)?\Z")
REQUIRED = ("id", "name", "publisher", "description", "homepage", "license", "upstream", "architectures", "kind", "status")
KNOWN = set(REQUIRED) | {"tags", "locale", "scope", "silent", "checked_on", "notes", "evidence"}


class Failure(Exception):
    pass


def say(*args):
    print(*args, file=sys.stderr)


# --- A small YAML reader: the subset winget's manifests are written in ---
#
# Block mappings and sequences by indentation, plain, 'single' and "double"
# quoted scalars, block scalars (| and >), empty flow collections and
# flat flow lists, comments. Every scalar is text (a manifest's 4.76 is a
# version, not a number).


def _strip_comment(s):
    quote = None
    for i, c in enumerate(s):
        if quote:
            if c == quote:
                quote = None
        elif c in "'\"" and (i == 0 or s[i - 1] in " :-[,{"):
            quote = c
        elif c == "#" and (i == 0 or s[i - 1] in " \t"):
            return s[:i].rstrip()
    return s.rstrip()


def _scalar(s):
    s = s.strip()
    if not s or s == "~" or s == "null":
        return None
    if s.startswith("'") and s.endswith("'") and len(s) >= 2:
        return s[1:-1].replace("''", "'")
    if s.startswith('"') and s.endswith('"') and len(s) >= 2:
        return json.loads(s)
    if s == "[]":
        return []
    if s == "{}":
        return {}
    if s.startswith("[") and s.endswith("]"):
        return [_scalar(x) for x in s[1:-1].split(",") if x.strip()]
    return s


def _key_value(content):
    """("Key", "rest") when content is a mapping entry, else None."""
    if content.startswith(("'", '"')):
        end = content.find(content[0], 1)
        if end > 0 and content[end + 1 : end + 2] == ":" and content[end + 2 : end + 3] in ("", " "):
            return _scalar(content[: end + 1]), content[end + 2 :].strip()
        return None
    m = re.match(r"([^\s:#][^:]*?):(?: (.*)|$)", content)
    if not m:
        return None
    return m.group(1).strip(), (m.group(2) or "").strip()


def parse_yaml(text):
    lines = []
    raw = text.replace("\r\n", "\n").split("\n")
    for n, line in enumerate(raw):
        if line.strip() in ("---", "...") and not line.startswith(" "):
            continue
        lines.append([n, len(line) - len(line.lstrip(" ")), line])
    pos = [0]

    def skip_blank():
        while pos[0] < len(lines):
            stripped = _strip_comment(lines[pos[0]][2]).strip()
            if stripped:
                return True
            pos[0] += 1
        return False

    def current():
        n, indent, line = lines[pos[0]]
        return indent, _strip_comment(line)[indent:]

    def block_scalar(indent, style):
        out = []
        while pos[0] < len(lines):
            line = lines[pos[0]][2]
            if line.strip() and lines[pos[0]][1] <= indent:
                break
            out.append(line)
            pos[0] += 1
        while out and not out[-1].strip():
            out.pop()
        cut = min((len(x) - len(x.lstrip(" ")) for x in out if x.strip()), default=0)
        body = [x[cut:] for x in out]
        text = "\n".join(body) if style.startswith("|") else " ".join(x.strip() for x in body if x.strip())
        return text if style.endswith("-") else text + "\n"

    def value_after(indent, rest):
        """The value of 'key: rest' at indent."""
        if rest in ("|", "|-", "|+", ">", ">-", ">+"):
            pos[0] += 1
            return block_scalar(indent, rest)
        pos[0] += 1
        if rest:
            return _scalar(rest)
        if not skip_blank():
            return None
        ind, content = current()
        if ind > indent or (ind == indent and (content == "-" or content.startswith("- "))):
            return node(ind)
        return None

    def node(indent):
        ind, content = current()
        if content == "-" or content.startswith("- "):
            return sequence(ind)
        return mapping(ind)

    def sequence(indent):
        out = []
        while skip_blank():
            ind, content = current()
            if ind != indent or not (content == "-" or content.startswith("- ")):
                break
            item = content[1:].lstrip(" ")
            if not item:
                pos[0] += 1
                if skip_blank() and current()[0] > indent:
                    out.append(node(current()[0]))
                else:
                    out.append(None)
                continue
            col = ind + (len(content) - len(item))
            if _key_value(item) is not None or item.startswith("- "):
                # The item's first line starts a mapping (or sequence) at col.
                lines[pos[0]] = [lines[pos[0]][0], col, " " * col + item]
                out.append(node(col))
            else:
                out.append(_scalar(item))
                pos[0] += 1
        return out

    def mapping(indent):
        out = {}
        while skip_blank():
            ind, content = current()
            if ind != indent or content == "-" or content.startswith("- "):
                if ind > indent:
                    raise Failure(f"YAML line {lines[pos[0]][0] + 1}: unexpected indentation")
                break
            kv = _key_value(content)
            if kv is None:
                raise Failure(f"YAML line {lines[pos[0]][0] + 1}: not a 'key: value': {content!r}")
            key, rest = kv
            out[key] = value_after(indent, rest)
        return out

    if not skip_blank():
        return {}
    return node(current()[0])


# --- Versions, as winget orders them ---


def _version_parts(v):
    out = []
    for part in v.split("."):
        m = re.match(r"(\d*)(.*)", part)
        out.append((int(m.group(1)) if m.group(1) else 0, m.group(2)))
    return out


def compare_versions(a, b):
    pa, pb = _version_parts(a), _version_parts(b)
    n = max(len(pa), len(pb))
    pa += [(0, "")] * (n - len(pa))
    pb += [(0, "")] * (n - len(pb))
    for x, y in zip(pa, pb):
        if x[0] != y[0]:
            return -1 if x[0] < y[0] else 1
        if x[1] != y[1]:
            # "1.0" is above "1.0-beta": a suffix is a pre-release.
            if not x[1] or not y[1]:
                return 1 if not x[1] else -1
            return -1 if x[1].lower() < y[1].lower() else 1
    return 0


def newest(versions):
    return max(versions, key=functools.cmp_to_key(compare_versions))


def manifest_dir(upstream):
    parts = upstream.split(".")
    return "manifests/" + upstream[0].lower() + "/" + "/".join(parts)


# --- The catalogue's source ---


def load_programs(folder=PROGRAMS):
    programs, errors = [], []
    for path in sorted(Path(folder).glob("*.toml")):
        try:
            with open(path, "rb") as f:
                p = tomllib.load(f)
        except (OSError, tomllib.TOMLDecodeError) as e:
            errors.append(f"{path.name}: {e}")
            continue
        p["_file"] = path.name
        programs.append(p)
    return programs, errors


def check_program(p):
    """What is wrong with one source file, in words."""
    where = p.get("_file", "?")
    errors = []

    def err(text):
        errors.append(f"{where}: {text}")

    for key in REQUIRED:
        if key not in p:
            err(f"no {key!r}")
    for key in p:
        if key != "_file" and key not in KNOWN:
            err(f"unknown field {key!r} (a typo?)")
    for key in ("id", "name", "publisher", "description", "homepage", "license", "upstream", "kind", "status",
                "locale", "scope", "silent", "checked_on", "notes", "evidence"):
        if key in p and (not isinstance(p[key], str) or not p[key].strip()):
            err(f"{key!r} is not text")
    if errors:
        return errors
    if not PLAIN.match(p["id"]):
        err(f"id {p['id']!r} is not a plain name (letters, digits, '.', '-', '_', '+')")
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9.+_-]*", p["upstream"]) or "." not in p["upstream"]:
        err(f"upstream {p['upstream']!r} is not a winget package identifier")
    for key, most in LIMITS.items():
        if len(p[key]) > most:
            err(f"{key!r} is longer than {most} characters")
    for key in ("name", "publisher", "license", "homepage"):
        if "\n" in p[key]:
            err(f"{key!r} is more than one line")
    if not p["homepage"].startswith("https://"):
        err("homepage is not an https:// address")
    arches = p["architectures"]
    if not isinstance(arches, list) or not arches or any(a not in ARCHES for a in arches) or len(set(arches)) != len(arches):
        err(f"architectures is not a list of {', '.join(ARCHES)}")
    if p["kind"] not in KINDS:
        err(f"kind {p['kind']!r} is not one of {', '.join(KINDS)}")
    if "scope" in p and p["scope"] not in SCOPES:
        err("scope is user or machine")
    if p["kind"] in ("zip", "portable") and "silent" in p:
        err("a portable program takes no silent switches")
    if "silent" in p and (len(p["silent"]) > 300 or p["silent"].count('"') % 2):
        err("silent is longer than 300 characters or has an unclosed quote")
    tags = p.get("tags", [])
    if not isinstance(tags, list) or len(tags) > 20 or any(not isinstance(t, str) or not t or len(t) > 40 for t in tags):
        err("tags is a list of at most 20 words of at most 40 characters")
    status = p["status"]
    if status not in STATUSES:
        err(f"status {status!r} is not one of {', '.join(STATUSES)}")
    if status != "untested":
        if "checked_on" not in p:
            err("a program that works says which OTW it was checked on (checked_on)")
        if "evidence" not in p:
            err("a program that works says what showed it (evidence: a test, an issue)")
    if "checked_on" in p and not OTW_VERSION.match(p["checked_on"]):
        err(f"checked_on {p['checked_on']!r} is not an OTW version such as 0.5 or 0.6.1")
    if status == "works-with-notes" and "notes" not in p:
        err("works-with-notes needs notes")
    if "notes" in p and len(p["notes"]) > MAX_NOTES:
        err(f"notes is longer than {MAX_NOTES} characters")
    if any(c in p.get("notes", "") + p["description"] for c in "\r\t\x00"):
        err("description and notes are plain text (no tabs or control characters)")
    return errors


def check_locked(p, entry):
    """What is wrong with a program's lock entry, in words."""
    where = f"lock {p['id']}"
    errors = []
    if not entry:
        return [f"{where}: not in the lock (run: scripts/catalogue.py refresh --only {p['id']})"]
    if entry.get("upstream") != p["upstream"]:
        errors.append(f"{where}: refreshed from {entry.get('upstream')!r}, the source says {p['upstream']!r} (refresh it)")
    if not PLAIN.match(str(entry.get("version", ""))) or len(entry["version"]) > 64:
        errors.append(f"{where}: version {entry.get('version')!r} is not a plain name")
    installers = entry.get("installers") or []
    arches = [i.get("arch") for i in installers]
    if sorted(arches) != sorted(p["architectures"]):
        errors.append(f"{where}: installers for {arches}, the source asks for {p['architectures']} (refresh it)")
    for i in installers:
        w = f"{where} {i.get('arch')}"
        if i.get("kind") != p["kind"]:
            errors.append(f"{w}: kind {i.get('kind')!r}, the source says {p['kind']!r} (refresh it)")
        url = i.get("url", "")
        if not url.startswith("https://") or len(url) > 500 or not all(0x21 <= ord(c) < 0x7F for c in url) or "\\" in url:
            errors.append(f"{w}: the address {url!r} is not a usable https:// address")
        if not SHA256.match(str(i.get("sha256", ""))):
            errors.append(f"{w}: no SHA-256 (64 lowercase hex digits)")
        size = i.get("size")
        if not isinstance(size, int) or not 0 < size <= MAX_INSTALLER:
            errors.append(f"{w}: no size (whole bytes, at most 4 GiB)")
        if i.get("kind") == "exe" and not i.get("silent"):
            errors.append(f"{w}: an exe without silent switches")
        if i.get("kind") == "zip" and not str(i.get("exe", "")).lower().endswith(".exe"):
            errors.append(f"{w}: a zip without the .exe in it")
        if i.get("verified") is not None and not isinstance(i.get("verified"), str):
            errors.append(f"{w}: verified is when (text) or null")
    return errors


def load_lock(path=LOCK):
    if not Path(path).exists():
        return {"programs": []}
    with open(path) as f:
        return json.load(f)


def check_all(programs, lock, file_errors=()):
    errors = list(file_errors)
    seen = {}
    for p in programs:
        errors += check_program(p)
        pid = str(p.get("id", "")).lower()
        if pid in seen:
            errors.append(f"{p['_file']}: id {p['id']!r} is {seen[pid]}'s too")
        seen[pid] = p["_file"]
    if errors:
        return errors
    locked = {e.get("id", "").lower(): e for e in lock.get("programs", [])}
    for p in programs:
        errors += check_locked(p, locked.get(p["id"].lower()))
    for pid in locked:
        if pid not in seen:
            errors.append(f"lock {locked[pid].get('id')}: no source file lists it (refresh drops it)")
    return errors


# --- Fetching, politely ---


class Remote:
    def __init__(self, api=API, raw=RAW, token=None, delay=1.0, timeout=60, makers=None):
        self.api, self.raw, self.token, self.delay, self.timeout = api, raw, token, delay, timeout
        # The self-test's (prefix, local server) for the makers' addresses.
        self.makers = makers
        self.last = 0.0
        self.requests = 0

    def _github(self, url, accept=None):
        """A request to GitHub (the token goes only there), after a pause."""
        wait = self.last + self.delay - time.monotonic()
        if wait > 0:
            time.sleep(wait)
        self.last = time.monotonic()
        self.requests += 1
        headers = {"User-Agent": USER_AGENT}
        if accept:
            headers["Accept"] = accept
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        req = urllib.request.Request(url, headers=headers)
        try:
            with urllib.request.urlopen(req, timeout=self.timeout) as r:
                return r.read(16 << 20)
        except urllib.error.HTTPError as e:
            if e.code in (403, 429):
                raise Failure(f"{url}: GitHub said {e.code} (rate limit? set GITHUB_TOKEN)") from None
            raise

    def commit(self):
        sha = self._github(f"{self.api}/repos/{WINGET_REPO}/commits/{WINGET_BRANCH}", "application/vnd.github.sha")
        sha = sha.decode().strip()
        if not re.fullmatch(r"[0-9a-f]{40}", sha):
            raise Failure(f"GitHub gave no commit for {WINGET_REPO} {WINGET_BRANCH}: {sha[:80]!r}")
        return sha

    def versions(self, upstream, ref):
        path = urllib.parse.quote(manifest_dir(upstream))
        listing = json.loads(self._github(f"{self.api}/repos/{WINGET_REPO}/contents/{path}?ref={ref}", "application/vnd.github+json"))
        if not isinstance(listing, list):
            raise Failure(f"{upstream}: {manifest_dir(upstream)} is not a folder of versions")
        # Version folders start with a digit; the others are other packages
        # (Mozilla.Firefox.de, VideoLAN.VLC.Nightly).
        return [e["name"] for e in listing if e.get("type") == "dir" and re.match(r"\d[0-9A-Za-z.+_-]*\Z", e["name"])]

    def manifest(self, upstream, version, ref):
        """(text, the address to cite) of a version's installer manifest."""
        folder = urllib.parse.quote(f"{manifest_dir(upstream)}/{version}")
        for name in (f"{upstream}.installer.yaml", f"{upstream}.yaml"):
            url = f"{self.raw}/{WINGET_REPO}/{ref}/{folder}/{urllib.parse.quote(name)}"
            try:
                return self._github(url).decode("utf-8-sig"), f"https://github.com/{WINGET_REPO}/blob/{ref}/{folder}/{urllib.parse.quote(name)}"
            except urllib.error.HTTPError as e:
                if e.code != 404:
                    raise
        raise Failure(f"{upstream} {version}: no installer manifest")

    def _open_maker(self, url, method="GET"):
        # No token here: these are the makers' servers.
        if self.makers and url.startswith(self.makers[0]):
            url = self.makers[1] + url[len(self.makers[0]) :]
        req = urllib.request.Request(url, method=method, headers={"User-Agent": USER_AGENT})
        return urllib.request.urlopen(req, timeout=self.timeout)

    def head_size(self, url):
        try:
            with self._open_maker(url, "HEAD") as r:
                n = r.headers.get("Content-Length")
                return int(n) if n and n.isdigit() else None
        except (urllib.error.URLError, OSError) as e:
            raise Failure(f"{url}: {e}") from None

    def download(self, url, cap):
        """(size, sha256) of the bytes at url, streamed, refused past cap."""
        h = hashlib.sha256()
        size = 0
        try:
            with self._open_maker(url) as r:
                length = r.headers.get("Content-Length")
                if length and length.isdigit() and int(length) > cap:
                    raise Failure(f"{url}: {length} bytes, more than --max-bytes {cap}")
                while True:
                    chunk = r.read(1 << 20)
                    if not chunk:
                        break
                    size += len(chunk)
                    if size > cap:
                        raise Failure(f"{url}: more than --max-bytes {cap} bytes")
                    h.update(chunk)
                if length and length.isdigit() and int(length) != size:
                    raise Failure(f"{url}: {size} bytes came, the server said {length}")
        except (urllib.error.URLError, OSError) as e:
            raise Failure(f"{url}: {e}") from None
        return size, h.hexdigest()


# --- Refresh ---


def select_installers(p, doc, version):
    """The manifest's installers the program takes, one per architecture,
    as the index's entries; and what they write in the uninstall list."""
    if doc.get("PackageIdentifier") != p["upstream"]:
        raise Failure(f"{p['id']}: the manifest is {doc.get('PackageIdentifier')!r}'s, not {p['upstream']!r}")
    if str(doc.get("PackageVersion")) != version:
        raise Failure(f"{p['id']}: the manifest says version {doc.get('PackageVersion')!r} in folder {version}")
    root_switches = doc.get("InstallerSwitches") or {}
    chosen = {}
    for item in doc.get("Installers") or []:
        m = {k: doc[k] for k in INHERITED if k in doc}
        m.update(item)
        switches = dict(root_switches)
        switches.update(item.get("InstallerSwitches") or {})
        kind = WINGET_KIND.get(str(m.get("InstallerType", "")).lower())
        if kind == "zip" and str(m.get("NestedInstallerType", "")).lower() != "portable":
            kind = None
        arch = str(m.get("Architecture", "")).lower()
        if kind != p["kind"] or arch not in p["architectures"]:
            continue
        if "locale" in p and m.get("InstallerLocale") not in (None, p["locale"]):
            continue
        if "scope" in p and m.get("Scope") not in (None, p["scope"]):
            continue
        if arch in chosen:
            raise Failure(f"{p['id']}: the manifest has more than one {p['kind']} installer for {arch}; narrow it with locale or scope")
        chosen[arch] = (m, switches)
    missing = [a for a in p["architectures"] if a not in chosen]
    if missing:
        raise Failure(f"{p['id']} {version}: the manifest has no {p['kind']} installer for {', '.join(missing)}")
    out, arps, depends = [], [], set()
    for arch in p["architectures"]:
        m, switches = chosen[arch]
        url = str(m.get("InstallerUrl", ""))
        if not url.startswith("https://"):
            raise Failure(f"{p['id']} {arch}: the installer's address {url!r} is not https://")
        sha = str(m.get("InstallerSha256", "")).lower()
        if not SHA256.match(sha):
            raise Failure(f"{p['id']} {arch}: the manifest gives no SHA-256")
        i = {"arch": arch, "kind": p["kind"], "url": url, "sha256": sha}
        silent = p.get("silent")
        if silent is None and p["kind"] not in ("zip", "portable") and switches.get("Silent"):
            silent = " ".join(s for s in (switches.get("Silent"), switches.get("Custom")) if s)
        if silent:
            i["silent"] = silent
        if p["kind"] == "exe" and not silent:
            raise Failure(f"{p['id']} {arch}: an exe installer without silent switches (give silent in the source)")
        if p["kind"] in ("zip", "portable"):
            i["scope"] = "user"
            if p["kind"] == "zip":
                nested = (m.get("NestedInstallerFiles") or [{}])[0] or {}
                if not nested.get("RelativeFilePath"):
                    raise Failure(f"{p['id']} {arch}: a zip without the program in it named")
                i["exe"] = nested["RelativeFilePath"]
                if nested.get("PortableCommandAlias"):
                    i["alias"] = nested["PortableCommandAlias"]
        elif m.get("Scope") in SCOPES:
            i["scope"] = m["Scope"]
        if m.get("ProductCode") and p["kind"] not in ("zip", "portable"):
            i["product_code"] = str(m["ProductCode"])
        i["upstream_type"] = str(m.get("InstallerType", "")).lower()
        out.append(i)
        arp = ((m.get("AppsAndFeaturesEntries") or [{}])[0]) or {}
        arps.append({
            "display_name": arp.get("DisplayName"),
            "publisher": arp.get("Publisher"),
            "display_version": arp.get("DisplayVersion"),
            "product_code": arp.get("ProductCode"),
            "upgrade_code": arp.get("UpgradeCode"),
        })
        for d in ((m.get("Dependencies") or {}).get("PackageDependencies") or []):
            if isinstance(d, dict) and d.get("PackageIdentifier"):
                depends.add(d["PackageIdentifier"])
    # What every installer writes alike.
    uninstall = {k: arps[0][k] for k in arps[0] if arps[0][k] and all(a[k] == arps[0][k] for a in arps)}
    return out, uninstall, sorted(depends)


def now_utc():
    return datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def refresh(programs, old_lock, remote, verify=False, only=(), cap=3 << 30, log=say):
    old = {e["id"].lower(): e for e in old_lock.get("programs", [])}
    ref = remote.commit()
    log(f"winget-pkgs at {ref}")
    entries = []
    for p in programs:
        if only and p["id"].lower() not in only:
            if p["id"].lower() in old:
                entries.append(old[p["id"].lower()])
            continue
        versions = remote.versions(p["upstream"], ref)
        if not versions:
            raise Failure(f"{p['id']}: {manifest_dir(p['upstream'])} has no versions")
        version = newest(versions)
        text, cite = remote.manifest(p["upstream"], version, ref)
        installers, uninstall, depends = select_installers(p, parse_yaml(text), version)
        before = {(i["url"], i["sha256"]): i for i in (old.get(p["id"].lower()) or {}).get("installers", [])}
        for i in installers:
            kept = before.get((i["url"], i["sha256"]))
            if verify:
                log(f"  {p['id']} {version} {i['arch']}: downloading {i['url']}")
                size, sha = remote.download(i["url"], cap)
                if sha != i["sha256"]:
                    raise Failure(f"{p['id']} {i['arch']}: {i['url']} has SHA-256 {sha}, the manifest says {i['sha256']}")
                i["size"], i["verified"] = size, now_utc()
            elif kept and kept.get("verified") and kept.get("size"):
                i["size"], i["verified"] = kept["size"], kept["verified"]
            else:
                size = remote.head_size(i["url"])
                if not size:
                    raise Failure(f"{p['id']} {i['arch']}: {i['url']} gives no Content-Length (refresh --verify)")
                i["size"], i["verified"] = size, None
        entry = {"id": p["id"], "upstream": p["upstream"], "version": version, "manifest": cite, "installers": installers}
        if uninstall:
            entry["uninstall"] = uninstall
        if depends:
            entry["depends_on"] = depends
        log(f"{p['id']}: {version} ({', '.join(i['arch'] + (' verified' if i['verified'] else '') for i in installers)})")
        entries.append(entry)
    return {
        "comment": "Generated by scripts/catalogue.py refresh: do not edit by hand. " + ATTRIBUTION,
        "source": f"https://github.com/{WINGET_REPO}",
        "source_licence": "MIT",
        "winget_commit": ref,
        "refreshed_at": now_utc(),
        "programs": entries,
    }


def write_json(path, data):
    path = Path(path)
    tmp = path.with_name(path.name + ".tmp")
    with open(tmp, "w") as f:
        json.dump(data, f, indent=1, ensure_ascii=True)
        f.write("\n")
    os.replace(tmp, path)


# --- Build ---


def git_time(folder):
    try:
        out = subprocess.run(["git", "-C", str(folder), "log", "-1", "--format=%ct", "--", "."], capture_output=True, text=True, timeout=30)
        return int(out.stdout.strip() or 0)
    except (OSError, ValueError, subprocess.SubprocessError):
        return 0


def iso_seconds(text):
    try:
        return int(datetime.datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp())
    except (AttributeError, ValueError):
        return 0


def build_index(programs, lock, serial, allow_unverified=False):
    errors = check_all(programs, lock)
    if errors:
        raise Failure("the catalogue does not check:\n  " + "\n  ".join(errors))
    locked = {e["id"].lower(): e for e in lock["programs"]}
    out = []
    for p in sorted(programs, key=lambda p: (p["name"].lower(), p["id"].lower())):
        e = locked[p["id"].lower()]
        installers = []
        for i in e["installers"]:
            if not i.get("verified") and not allow_unverified:
                raise Failure(f"{p['id']} {i['arch']}: not verified (refresh --verify, or --allow-unverified for a test tree)")
            installers.append({k: i[k] for k in ("arch", "url", "size", "sha256", "kind", "silent", "scope", "product_code", "exe", "alias") if k in i})
        program = {
            "id": p["id"],
            "name": p["name"],
            "publisher": p["publisher"],
            "version": e["version"],
            "description": p["description"].strip(),
            "homepage": p["homepage"],
            "license": p["license"],
        }
        if p.get("tags"):
            program["tags"] = p["tags"]
        program["installers"] = installers
        if e.get("uninstall"):
            program["uninstall"] = e["uninstall"]
        otw = {"status": p["status"]}
        if p.get("checked_on"):
            otw["checked_on"] = p["checked_on"]
        if p.get("notes"):
            otw["notes"] = p["notes"].strip()
        program["otw"] = otw
        out.append(program)
    return {
        "format": 1,
        "serial": serial,
        "name": NAME,
        "attribution": ATTRIBUTION,
        "refreshed_at": lock.get("refreshed_at"),
        "programs": out,
    }


def build(out_dir, programs, lock, serial=None, allow_unverified=False):
    if serial is None:
        serial = max(iso_seconds(lock.get("refreshed_at", "")), git_time(CATALOGUE))
    if serial <= 0:
        raise Failure("no serial: the lock has no refresh time and catalogue/ no commit (give --serial)")
    index = build_index(programs, lock, serial, allow_unverified)
    out_dir = Path(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    for stale in ("index.sig", "otw-apps.json"):
        (out_dir / stale).unlink(missing_ok=True)
    write_json(out_dir / "index.json", index)
    return index


def sign(out_dir, key, name=NAME):
    if not Path(key).is_file():
        raise Failure(f"no key {key}")
    if not (Path(out_dir) / "index.json").is_file():
        raise Failure(f"{out_dir} has no index.json: build it first")
    r = subprocess.run(["bash", str(DEV_APP_REPO), "sign", str(out_dir), "--key", str(key), "--name", name], capture_output=True, text=True)
    if r.returncode:
        raise Failure("dev-app-repo.sh sign failed: " + (r.stderr or r.stdout).strip())
    return r.stdout


# --- Self-test: no network ---


SELF_TEST_PROGRAMS = {
    "tool.toml": """
id = "Example.Tool"
name = "Example Tool"
publisher = "Example"
description = "A made-up tool.\\nIts second line."
homepage = "https://example.test/tool"
license = "MIT"
tags = ["utility"]
upstream = "Example.Tool"
architectures = ["x64", "x86"]
kind = "nullsoft"
locale = "en-US"
checked_on = "0.5"
status = "works"
evidence = "self-test"
""",
    "viewer.toml": """
id = "Example.Viewer"
name = "Example Viewer"
publisher = "Example"
description = "A made-up portable viewer."
homepage = "https://example.test/viewer"
license = "Freeware"
upstream = "Example.Viewer"
architectures = ["x64"]
kind = "zip"
checked_on = "0.5"
status = "works-with-notes"
notes = "Its settings window is slow to open."
evidence = "self-test"
""",
    "setup.toml": """
id = "Example.Setup"
name = "A Setup"
publisher = "Example"
description = "A made-up program with an exe installer."
homepage = "https://example.test/setup"
license = "GPL-2.0"
upstream = "Example.Setup"
architectures = ["x64"]
kind = "exe"
status = "untested"
""",
}

SELF_TEST_MANIFESTS = {
    # The newest is 1.10 (above 1.9); a sub-package folder is passed over.
    "Example.Tool": {
        "1.9": None,
        "1.10": """# Created with a tool
PackageIdentifier: Example.Tool
PackageVersion: '1.10'
InstallerType: nullsoft   # inherited
Scope: machine
InstallerSwitches:
  Silent: /S
ProductCode: Example Tool
Installers:
- Architecture: x86
  InstallerLocale: en-US
  InstallerUrl: https://HOST/tool-1.10-x86.exe
  InstallerSha256: SHA(tool-x86)
- Architecture: x86
  InstallerLocale: de
  InstallerUrl: https://HOST/tool-1.10-x86-de.exe
  InstallerSha256: SHA(tool-x86-de)
- Architecture: x64
  InstallerLocale: en-US
  InstallerUrl: https://HOST/tool-1.10-x64.exe
  InstallerSha256: SHA(tool-x64)
  AppsAndFeaturesEntries:
  - DisplayName: Example Tool (x64)
- Architecture: x64
  InstallerType: wix
  InstallerUrl: https://HOST/tool-1.10-x64.msi
  InstallerSha256: SHA(tool-msi)
ManifestType: installer
ManifestVersion: 1.9.0
""",
        "Beta": None,
    },
    "Example.Viewer": {
        "2.0": """PackageIdentifier: Example.Viewer
PackageVersion: "2.0"
ReleaseNotes: |-
  Line one.
  Line two: with a colon.
Installers:
- Architecture: x64
  InstallerType: zip
  NestedInstallerType: portable
  NestedInstallerFiles:
  - RelativeFilePath: viewer-2.0/viewer.exe
    PortableCommandAlias: viewer
  InstallerUrl: https://HOST/viewer-2.0.zip
  InstallerSha256: SHA(viewer)
ManifestType: installer
""",
    },
    "Example.Setup": {
        "3.1": """PackageIdentifier: Example.Setup
PackageVersion: 3.1
Installers:
- Architecture: x64
  InstallerType: exe
  Scope: user
  InstallerSwitches:
    Silent: /quiet
    Custom: /norestart
  InstallerUrl: https://HOST/setup-3.1.exe
  InstallerSha256: SHA(setup)
  Dependencies:
    PackageDependencies:
    - PackageIdentifier: Example.Runtime
""",
    },
}


class FakeWinget:
    """A fake GitHub (commits, contents, raw) and makers' server."""

    def __init__(self, files):
        self.files = files  # path -> bytes
        self.seen = []
        self.headers = []
        fake = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def _serve(self, body):
                fake.seen.append(self.path)
                fake.headers.append((self.path, self.headers.get("Authorization")))
                path = urllib.parse.unquote(self.path.split("?")[0])
                data = fake.files.get(path)
                if data is None:
                    self.send_response(404)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                if body:
                    self.wfile.write(data)

            def do_GET(self):
                self._serve(True)

            def do_HEAD(self):
                self._serve(False)

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def self_test_tree(base):
    """The fake GitHub's files, the installers' bytes by name."""
    payload = {name: f"made-up installer {name}".encode() * 7 for name in ("tool-x86", "tool-x86-de", "tool-x64", "tool-msi", "viewer", "setup")}
    sha = {name: hashlib.sha256(data).hexdigest().upper() for name, data in payload.items()}
    ref = "0123456789abcdef0123456789abcdef01234567"
    files = {f"/api/repos/{WINGET_REPO}/commits/{WINGET_BRANCH}": ref.encode()}
    for pid, versions in SELF_TEST_MANIFESTS.items():
        folder = manifest_dir(pid)
        listing = [{"name": v, "type": "dir"} for v in versions] + [{"name": f"{pid}.yaml", "type": "file"}]
        files[f"/api/repos/{WINGET_REPO}/contents/{folder}"] = json.dumps(listing).encode()
        for v, text in versions.items():
            if text is None:
                continue
            text = re.sub(r"SHA\(([\w-]+)\)", lambda m: sha[m.group(1)], text).replace("https://HOST", "https://example.test/dl")
            files[f"/raw/{WINGET_REPO}/{ref}/{folder}/{v}/{pid}.installer.yaml"] = text.encode()
    urls = {
        "tool-x86": "tool-1.10-x86.exe", "tool-x86-de": "tool-1.10-x86-de.exe", "tool-x64": "tool-1.10-x64.exe",
        "tool-msi": "tool-1.10-x64.msi", "viewer": "viewer-2.0.zip", "setup": "setup-3.1.exe",
    }
    for name, file in urls.items():
        files[f"/dl/{file}"] = payload[name]
    return files, ref


def expect(cond, what):
    if not cond:
        raise Failure("self-test: " + what)


def expect_failure(fn, words):
    try:
        fn()
    except Failure as e:
        expect(words in str(e), f"the failure says {words!r}: {e}")
        return
    raise Failure(f"self-test: no failure where one saying {words!r} was due")


def self_test(write_fixture=False):
    # The YAML reader on what manifests have.
    doc = parse_yaml("""# c
A: 1.10   # a comment
B: 'it''s'
C: "x: y #"
D:
- E: 1
  F:
  - G: h
    I: j
- k
L: |-
  one
  two
M: []
N:
  O: P
""")
    expect(doc == {"A": "1.10", "B": "it's", "C": "x: y #", "D": [{"E": "1", "F": [{"G": "h", "I": "j"}]}, "k"],
                   "L": "one\ntwo", "M": [], "N": {"O": "P"}}, f"YAML: {doc}")
    expect(newest(["1.9", "1.10", "1.2.3"]) == "1.10" and newest(["3.0.9", "3.0.10.1"]) == "3.0.10.1", "versions")
    expect(compare_versions("1.0", "1.0.0") == 0 and compare_versions("1.0-beta", "1.0") < 0, "versions with suffixes")
    expect(manifest_dir("Notepad++.Notepad++") == "manifests/n/Notepad++/Notepad++", "manifest folders")

    with tempfile.TemporaryDirectory(prefix="catalogue-self-test.") as scratch:
        scratch = Path(scratch)
        src = scratch / "programs"
        src.mkdir()
        for name, text in SELF_TEST_PROGRAMS.items():
            (src / name).write_text(text)
        programs, file_errors = load_programs(src)
        expect(not file_errors and len(programs) == 3, f"source files: {file_errors}")
        expect(check_all(programs, {"programs": []}) != [], "an empty lock does not check")

        fake = FakeWinget({})
        try:
            files, ref = self_test_tree(fake.base)
            fake.files.update(files)
            remote = Remote(api=fake.base + "/api", raw=fake.base + "/raw", token="test-token", delay=0, timeout=10,
                            makers=("https://example.test", fake.base))
            P = {p["_file"]: p for p in programs}
            quiet = lambda *a: None  # noqa: E731
            lock = refresh(programs, {}, remote, log=quiet)
            expect(lock["winget_commit"] == ref and len(lock["programs"]) == 3, "refresh")
            by = {e["id"]: e for e in lock["programs"]}
            tool = by["Example.Tool"]
            expect(tool["version"] == "1.10", f"the newest version: {tool['version']}")
            expect([i["arch"] for i in tool["installers"]] == ["x64", "x86"], "the source's architectures, in its order")
            x64, x86 = tool["installers"]
            expect(x86["url"].endswith("tool-1.10-x86.exe"), "the locale chosen, the msi passed over")
            expect((x64["silent"], x64["scope"], x64["product_code"]) == ("/S", "machine", "Example Tool"), f"inherited fields: {x64}")
            expect(x64["sha256"] == x64["sha256"].lower() and x64["verified"] is None and x64["size"] == 7 * len(b"made-up installer tool-x64"), "size from HEAD, not verified")
            expect("uninstall" not in tool, "an uninstall entry only one installer has is not the program's")
            viewer = by["Example.Viewer"]["installers"][0]
            expect((viewer["exe"], viewer["alias"], viewer["scope"]) == ("viewer-2.0/viewer.exe", "viewer", "user") and "silent" not in viewer, f"zip: {viewer}")
            setup = by["Example.Setup"]
            expect(setup["installers"][0]["silent"] == "/quiet /norestart" and setup["depends_on"] == ["Example.Runtime"], f"exe: {setup}")
            expect(check_all(programs, lock) == [], f"the refreshed lock checks: {check_all(programs, lock)}")
            # The token went to GitHub only, never to the makers' server.
            expect(all((tok is None) == p.startswith("/dl/") for p, tok in fake.headers), f"the token's requests: {fake.headers}")
            expect_failure(lambda: build_index(programs, lock, 7), "not verified")

            # --verify downloads each once and checks it; a manifest whose
            # hash is wrong is refused and nothing is written.
            fake.seen.clear()
            lock = refresh(programs, lock, remote, verify=True, log=quiet)
            downloads = [p for p in fake.seen if p.startswith("/dl/")]
            expect(sorted(downloads) == sorted(set(downloads)) and len(downloads) == 4, f"each installer downloaded once: {downloads}")
            expect(all(i["verified"] for e in lock["programs"] for i in e["installers"]), "verified")
            fake.seen.clear()
            again = refresh(programs, lock, remote, log=quiet)
            expect(all(i["verified"] for e in again["programs"] for i in e["installers"]), "an unchanged installer stays verified")
            expect(not any(p.startswith("/dl/") for p in fake.seen), "and is not fetched again")
            fake.files[f"/dl/viewer-2.0.zip"] = b"another file"
            expect_failure(lambda: refresh(programs, lock, remote, verify=True, log=quiet), "the manifest says")
            expect_failure(lambda: refresh(programs, lock, remote, verify=True, cap=10, log=quiet), "--max-bytes")
            ambiguous = dict(P["tool.toml"], architectures=["x86"])
            del ambiguous["locale"]
            expect_failure(lambda: refresh([ambiguous], {}, remote, log=quiet), "more than one")
            no_arm = dict(P["tool.toml"], architectures=["arm64"])
            expect_failure(lambda: refresh([no_arm], {}, remote, log=quiet), "no nullsoft installer for arm64")
            # --only keeps the others as they were.
            part = refresh(programs, lock, remote, only={"example.setup"}, log=quiet)
            expect([e["id"] for e in part["programs"]] == [e["id"] for e in lock["programs"]], "--only")
        finally:
            fake.close()

        # check: what a reviewer would miss.
        P = {p["_file"]: p for p in programs}
        bad = [*programs, dict(P["setup.toml"], id="example.viewer", _file="dup.toml")]
        expect(any("is viewer.toml's too" in e for e in check_all(bad, lock)), "ids are unique (any case)")
        for change, words in (
            ({"status": "fine"}, "status 'fine'"),
            ({"homepage": "http://example.test"}, "https://"),
            ({"checked_on": "soon"}, "checked_on 'soon'"),
            ({"colour": "red"}, "unknown field"),
            ({"id": "../x"}, "plain name"),
            ({"architectures": ["mips"]}, "architectures"),
        ):
            expect(any(words in e for e in check_program(dict(P["tool.toml"], **change))), f"check says {words!r}")
        works = dict(P["tool.toml"])
        del works["evidence"]
        expect(any("evidence" in e for e in check_program(works)), "a program that works has evidence")
        notes = dict(P["setup.toml"], status="works-with-notes", checked_on="0.5", evidence="x")
        expect(any("needs notes" in e for e in check_program(notes)), "works-with-notes has notes")
        broken = json.loads(json.dumps(lock))
        broken["programs"][0]["installers"][0]["sha256"] = "abc"
        broken["programs"][1]["installers"][0]["url"] = "http://example.test/x.exe"
        errs = check_all(programs, broken)
        expect(any("SHA-256" in e for e in errs) and any("https://" in e for e in errs), f"the lock's hashes and addresses: {errs}")
        expect(any("not in the lock" in e for e in check_all(programs, {"programs": lock["programs"][1:]})), "every program is locked")

        # build: the index the App Center reads, the same every time.
        out = scratch / "out"
        lock = dict(lock, refreshed_at="2026-12-24T00:00:00Z")
        index = build(out, programs, lock, serial=7)
        text = (out / "index.json").read_text()
        expect(json.loads(text) == index and index["serial"] == 7 and index["format"] == 1, "build")
        expect([p["id"] for p in index["programs"]] == ["Example.Setup", "Example.Tool", "Example.Viewer"], "sorted by name")
        tool = index["programs"][1]
        expect(tool["otw"] == {"status": "works", "checked_on": "0.5"} and "evidence" not in tool, f"otw: {tool['otw']}")
        expect(index["programs"][2]["otw"]["notes"] == "Its settings window is slow to open.", "notes")
        expect(index["programs"][0]["otw"] == {"status": "untested"}, "untested")
        expect(all("upstream_type" not in i and "verified" not in i for p in index["programs"] for i in p["installers"]), "lock-only fields stay out")
        build(scratch / "again", programs, lock, serial=7)
        expect((scratch / "again" / "index.json").read_bytes() == text.encode(), "the same lock builds the same bytes")
        fixture = text
        if write_fixture:
            FIXTURE.parent.mkdir(parents=True, exist_ok=True)
            FIXTURE.write_text(fixture)
            say(f"wrote {FIXTURE.relative_to(ROOT)}")
        expect(FIXTURE.is_file() and FIXTURE.read_text() == fixture,
               f"the App Center's fixture {FIXTURE.relative_to(ROOT)} is what build writes (self-test --write-fixture)")

        # sign, with a scratch key in a scratch HOME: dev-app-repo.sh's code.
        if shutil.which("openssl") and subprocess.run(["openssl", "version"], capture_output=True, text=True).stdout.startswith("OpenSSL 3"):
            home = scratch / "home"
            home.mkdir()
            env = dict(os.environ, HOME=str(home))
            key = subprocess.run(["bash", str(DEV_APP_REPO), "key"], env=env, capture_output=True, text=True, check=True).stdout
            expect("PRIVATE" not in key, "the key is not printed")
            pem = home / ".local/share/otw-keys/otw-dev-apps.pem"
            printed = sign(out, pem)
            public = re.search(r"Public key:  ([0-9a-f]{64})", printed).group(1)
            info = json.loads((out / "otw-apps.json").read_text())
            expect(info == {"name": NAME, "key": public}, f"otw-apps.json: {info}")
            sig = (out / "index.sig").read_bytes()
            expect(len(sig) == 64, "a 64-byte signature")
            der = scratch / "pub.der"
            der.write_bytes(bytes.fromhex("302a300506032b6570032100" + public))
            ok = subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", str(der), "-rawin",
                                 "-in", str(out / "index.json"), "-sigfile", str(out / "index.sig")], capture_output=True)
            expect(ok.returncode == 0, "the signature verifies over index.json's bytes")
            expect_failure(lambda: sign(scratch / "nothing", pem), "no index.json")
        else:
            say("self-test: no OpenSSL 3, sign not tried")

    # The real catalogue checks.
    programs, file_errors = load_programs()
    errors = check_all(programs, load_lock(), file_errors)
    expect(not errors, "the catalogue does not check:\n  " + "\n  ".join(errors))
    print(f"catalogue self-test: ok ({len(programs)} programs in catalogue/)")


# --- The command line ---


def main(argv=None):
    ap = argparse.ArgumentParser(prog="catalogue.py", description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("refresh")
    r.add_argument("--verify", action="store_true")
    r.add_argument("--only", nargs="+", default=[])
    r.add_argument("--max-bytes", type=int, default=3 << 30)
    r.add_argument("--delay", type=float, default=1.0, help="seconds between requests to GitHub")
    sub.add_parser("check")
    b = sub.add_parser("build")
    b.add_argument("out")
    b.add_argument("--serial", type=int)
    b.add_argument("--allow-unverified", action="store_true")
    s = sub.add_parser("sign")
    s.add_argument("out")
    s.add_argument("--key", required=True)
    s.add_argument("--name", default=NAME)
    t = sub.add_parser("self-test")
    t.add_argument("--write-fixture", action="store_true")
    args = ap.parse_args(argv)
    try:
        if args.cmd == "self-test":
            self_test(args.write_fixture)
            return 0
        programs, file_errors = load_programs()
        if args.cmd == "check":
            errors = check_all(programs, load_lock(), file_errors)
            for e in errors:
                say(e)
            unverified = sum(1 for e in load_lock().get("programs", []) for i in e.get("installers", []) if not i.get("verified"))
            print(f"catalogue: {len(programs)} programs, {'ok' if not errors else f'{len(errors)} problems'}"
                  + (f"; {unverified} installers not verified (refresh --verify)" if unverified else ""))
            return 1 if errors else 0
        if file_errors:
            raise Failure("\n".join(file_errors))
        if args.cmd == "refresh":
            if args.max_bytes <= 0 or args.max_bytes > MAX_INSTALLER:
                raise Failure("--max-bytes is between 1 and 4 GiB")
            for p in programs:
                errs = check_program(p)
                if errs:
                    raise Failure("\n".join(errs))
            only = {x.lower() for x in args.only}
            unknown = only - {p["id"].lower() for p in programs}
            if unknown:
                raise Failure(f"--only: no program {', '.join(sorted(unknown))}")
            remote = Remote(token=os.environ.get("GITHUB_TOKEN") or None, delay=args.delay)
            lock = refresh(programs, load_lock(), remote, verify=args.verify, only=only, cap=args.max_bytes)
            write_json(LOCK, lock)
            print(f"wrote {LOCK.relative_to(ROOT)}: {len(lock['programs'])} programs, {remote.requests} requests to GitHub")
            return 0
        if args.cmd == "build":
            index = build(args.out, programs, load_lock(), args.serial, args.allow_unverified)
            print(f"wrote {Path(args.out) / 'index.json'}: {len(index['programs'])} programs, serial {index['serial']}, unsigned")
            return 0
        if args.cmd == "sign":
            print(sign(args.out, args.key, args.name), end="")
            print("OTW_CATALOGUE_KEY is the public key above (apps/app-center/src/repos.rs, PUBLISHED_KEY).")
            return 0
    except Failure as e:
        say(f"catalogue: {e}")
        return 1
    except urllib.error.URLError as e:
        say(f"catalogue: {e}")
        return 1
    return 2


if __name__ == "__main__":
    sys.exit(main())
