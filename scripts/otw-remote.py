#!/usr/bin/env python3
"""Drive an OTW machine's test bridge from the local network (#1787).

The bridge is off unless the machine's boot partition holds
\\EFI\\OTW\\BRIDGE.TXT with a secret (docs/test-bridge.md). Make one on a
prepared USB stick, keeping the secret here:

    scripts/otw-remote.py setup /run/media/$USER/OTW-ESP --name laptop

then, with the machine booted from it and on the same network:

    scripts/otw-remote.py --name laptop 192.168.1.50 hello
    scripts/otw-remote.py --name laptop 192.168.1.50 log --follow
    scripts/otw-remote.py --name laptop 192.168.1.50 stats
    scripts/otw-remote.py --name laptop 192.168.1.50 shot screen.png
    scripts/otw-remote.py --name laptop 192.168.1.50 key win+r
    scripts/otw-remote.py --name laptop 192.168.1.50 type "notepad"
    scripts/otw-remote.py --name laptop 192.168.1.50 move 10 -20
    scripts/otw-remote.py --name laptop 192.168.1.50 moveto 400 300
    scripts/otw-remote.py --name laptop 192.168.1.50 click [right] [double]
    scripts/otw-remote.py --name laptop 192.168.1.50 run "C:\\WINDOWS\\NOTEPAD.EXE"
    scripts/otw-remote.py --name laptop 192.168.1.50 get "C:\\OTW\\CRASH.TXT" crash.txt

Every request carries an HMAC-SHA256 under the secret, this boot's nonce
and a counter above the last the machine took; every answer carries one
too, checked here. The secret never crosses the network. Python's standard
library only. `--self-test` runs the script against a fake machine in this
process.
"""

import argparse
import hashlib
import hmac
import os
import secrets
import socket
import stat
import struct
import sys
import threading
import time
import zlib

VERSION = "otw-bridge-1"
PORT = 7787
KEY_DIR = os.path.join("~", ".local", "share", "otw-keys")


class BridgeError(Exception):
    pass


def key_path(name):
    if not name or not all(c.isalnum() or c in "-_." for c in name):
        raise BridgeError(f"a name is letters, digits, - _ and . only: {name!r}")
    return os.path.expanduser(os.path.join(KEY_DIR, f"otw-bridge-{name}.key"))


def load_secret(path):
    try:
        mode = os.stat(path).st_mode
        with open(path, encoding="ascii") as f:
            text = f.read().strip()
    except OSError as e:
        raise BridgeError(f"no key at {path} ({e.strerror}): make one with `setup`") from None
    if mode & (stat.S_IRWXG | stat.S_IRWXO):
        raise BridgeError(f"{path} may be read by others: chmod 600 it")
    try:
        secret = bytes.fromhex(text)
    except ValueError:
        secret = b""
    if len(secret) != 32:
        raise BridgeError(f"{path} does not hold 64 hex digits")
    return secret


def setup(mountpoint, name, new=False):
    """Write EFI/OTW/BRIDGE.TXT on the stick's boot partition at
    `mountpoint`, with this name's secret (made now, or the one kept)."""
    esp = os.path.join(mountpoint, "EFI")
    if not os.path.isdir(esp):
        raise BridgeError(f"{mountpoint} has no EFI folder: is it the stick's boot partition?")
    path = key_path(name)
    if os.path.exists(path) and not new:
        secret = load_secret(path)
        kept = "kept"
    else:
        secret = secrets.token_bytes(32)
        os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
        fd = os.open(path + ".new", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w", encoding="ascii") as f:
            f.write(secret.hex() + "\n")
        os.replace(path + ".new", path)
        kept = "made"
    folder = os.path.join(esp, "OTW")
    os.makedirs(folder, exist_ok=True)
    target = os.path.join(folder, "BRIDGE.TXT")
    with open(target, "w", encoding="ascii", newline="\n") as f:
        f.write("# OTW test bridge (docs/test-bridge.md): anyone on the local network who has\n")
        f.write("# this secret controls the computer while it runs OTW. Delete this file to\n")
        f.write("# switch the bridge off (at the next start).\n")
        f.write(secret.hex() + "\n")
    return target, path, kept


def request_mac(secret, method, path, boot, counter, body):
    message = f"{VERSION} request\n{method}\n{path}\n{boot}\n{counter}\n{hashlib.sha256(body).hexdigest()}"
    return hmac.new(secret, message.encode(), hashlib.sha256).digest()


def response_mac(secret, status, method, path, boot, counter, body):
    message = f"{VERSION} response\n{status}\n{method}\n{path}\n{boot}\n{counter}\n{hashlib.sha256(body).hexdigest()}"
    return hmac.new(secret, message.encode(), hashlib.sha256).digest()


def request_bytes(secret, host, method, path, boot, counter, body):
    mac = request_mac(secret, method, path, boot, counter, body)
    head = (
        f"{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-OTW-Boot: {boot}\r\nX-OTW-Counter: {counter}\r\n"
        f"X-OTW-MAC: {mac.hex()}\r\nContent-Length: {len(body)}\r\nConnection: close\r\n\r\n"
    )
    return head.encode() + body


def read_answer(sock, limit=256 << 20):
    data = bytearray()
    while True:
        chunk = sock.recv(65536)
        if not chunk:
            break
        data += chunk
        if len(data) > limit:
            raise BridgeError("the answer is too long")
    end = data.find(b"\r\n\r\n")
    if end < 0:
        raise BridgeError("the machine closed the connection without an answer")
    lines = data[:end].decode("ascii", "replace").split("\r\n")
    parts = lines[0].split(" ", 2)
    if len(parts) < 2 or not parts[0].startswith("HTTP/1.") or not parts[1].isdigit():
        raise BridgeError(f"not an answer: {lines[0]!r}")
    headers = {}
    for line in lines[1:]:
        name, _, value = line.partition(":")
        headers[name.strip().lower()] = value.strip()
    body = bytes(data[end + 4 :])
    if "content-length" in headers and int(headers["content-length"]) != len(body):
        raise BridgeError("the answer was cut short")
    return int(parts[1]), headers, body


class Bridge:
    def __init__(self, host, port, secret, timeout=60):
        self.host, self.port, self.secret, self.timeout = host, port, secret, timeout
        self.boot = None
        self.counter = 0
        self.kernel = None

    def exchange(self, method, path, body, boot, counter):
        try:
            with socket.create_connection((self.host, self.port), timeout=self.timeout) as sock:
                sock.sendall(request_bytes(self.secret, self.host, method, path, boot, counter, body))
                sock.shutdown(socket.SHUT_WR)
                status, headers, answer = read_answer(sock)
        except OSError as e:
            raise BridgeError(f"cannot reach {self.host}:{self.port}: {e} (is the bridge on, the machine on this network?)") from None
        mac = headers.get("x-otw-mac")
        if mac is None:
            text = answer.decode("utf-8", "replace")
            raise BridgeError(f"refused ({status}, an unsigned answer): {text}")
        wanted = response_mac(self.secret, status, method, path, boot, counter, answer)
        try:
            given = bytes.fromhex(mac)
        except ValueError:
            given = b""
        if not hmac.compare_digest(wanted, given):
            raise BridgeError("the answer is not signed with this secret: another machine, or someone in between")
        return status, answer

    def hello(self):
        challenge = secrets.token_hex(16)
        status, answer = self.exchange("GET", f"/hello?c={challenge}", b"", "-", 0)
        if status != 200:
            raise BridgeError(f"hello: {status} {answer.decode('utf-8', 'replace')}")
        fields = dict(line.split(" ", 1) for line in answer.decode().splitlines()[1:] if " " in line)
        self.boot, self.counter, self.kernel = fields["boot"], int(fields["counter"]), fields.get("kernel")
        return fields

    def call(self, method, path, body=b""):
        attempts = 6
        for attempt in range(attempts):
            if self.boot is None:
                self.hello()
            # (On a retry a little further on: another client, `log
            # --follow` say, takes counters too.)
            self.counter += 1 + (secrets.randbelow(8) if attempt else 0)
            status, answer = self.exchange(method, path, body, self.boot, self.counter)
            if status == 409 and attempt + 1 < attempts:
                # Another boot, or another client moved the counter on: a
                # refused request was not carried out, so it is sent again.
                self.boot = None
                continue
            if status != 200:
                raise BridgeError(f"{path}: {status} {answer.decode('utf-8', 'replace')}")
            return answer
        raise BridgeError(f"{path}: refused as stale {attempts} times")


def unrun(data, count):
    """The screen's runs (see baremetal/src/bridge/encode.rs) as RGB bytes."""
    out = bytearray()
    i, n = 0, len(data)
    while i < n and len(out) < count * 3:
        h = data[i]
        if h >= 0x80:
            out += data[i + 1 : i + 4] * (h - 0x7F)
            i += 4
        else:
            size = 3 * (h + 1)
            out += data[i + 1 : i + 1 + size]
            i += 1 + size
    if len(out) != count * 3:
        raise BridgeError("the screen's data is damaged")
    return bytes(out)


def png(width, height, rgb):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    stride = width * 3
    raw = b"".join(b"\x00" + rgb[y * stride : (y + 1) * stride] for y in range(height))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")


def shot_png(answer):
    head, _, data = answer.partition(b"\n")
    parts = head.decode("ascii", "replace").split()
    if len(parts) != 3 or parts[0] != "otw-shot":
        raise BridgeError("not a screenshot")
    width, height = int(parts[1]), int(parts[2])
    return width, height, png(width, height, unrun(data, width * height))


def split_log(answer):
    head, _, data = answer.partition(b"\n")
    parts = head.decode("ascii", "replace").split()
    if len(parts) != 3 or parts[0] != "otw-log":
        raise BridgeError("not a log")
    return int(parts[1]), data, int(parts[2])


def log_once(bridge, since, out):
    """Write the log from offset `since` on; the offset after it."""
    start, data, since_next = split_log(bridge.call("GET", f"/log?since={since}"))
    if start > since and since:
        out.write(f"[{start - since} bytes of the log are gone]\n".encode())
    out.write(data)
    out.flush()
    return since_next


def command(bridge, args, out=sys.stdout.buffer):
    what = args.command
    if what == "hello":
        fields = bridge.hello()
        out.write(f"boot {fields['boot']}, counter {fields['counter']}, kernel {fields.get('kernel')}\n".encode())
    elif what == "log":
        since = args.since
        while True:
            since_next = log_once(bridge, since, out)
            if not args.follow:
                break
            if since_next == since:
                time.sleep(1)
            since = since_next
    elif what == "stats":
        out.write(bridge.call("GET", "/stats"))
    elif what == "shot":
        width, height, image = shot_png(bridge.call("GET", "/shot"))
        with open(args.file, "wb") as f:
            f.write(image)
        out.write(f"{args.file}: {width}x{height}\n".encode())
    elif what == "key":
        out.write(bridge.call("POST", "/key", " ".join(args.names).encode()) + b"\n")
    elif what == "type":
        out.write(bridge.call("POST", "/type", args.text.encode()) + b"\n")
    elif what in ("move", "moveto"):
        out.write(bridge.call("POST", f"/{what}", f"{args.x} {args.y}".encode()) + b"\n")
    elif what == "click":
        out.write(bridge.call("POST", "/click", " ".join(args.how).encode()) + b"\n")
    elif what == "run":
        out.write(bridge.call("POST", "/run", args.line.encode()) + b"\n")
    elif what == "get":
        data = bridge.call("POST", "/get", args.path.encode())
        with open(args.file, "wb") as f:
            f.write(data)
        out.write(f"{args.file}: {len(data)} bytes\n".encode())


def parser():
    p = argparse.ArgumentParser(description="Drive an OTW machine's test bridge (docs/test-bridge.md).")
    p.add_argument("--name", default="default", help="which secret (~/.local/share/otw-keys/otw-bridge-NAME.key)")
    p.add_argument("--port", type=int, default=PORT)
    p.add_argument("--timeout", type=float, default=60)
    p.add_argument("host")
    sub = p.add_subparsers(dest="command", required=True)
    sub.add_parser("hello", help="the machine's boot and kernel")
    log = sub.add_parser("log", help="the kernel log")
    log.add_argument("--follow", "-f", action="store_true")
    log.add_argument("--since", type=int, default=0)
    sub.add_parser("stats", help="counters, network, display, processes")
    shot = sub.add_parser("shot", help="the screen as a PNG")
    shot.add_argument("file")
    key = sub.add_parser("key", help="keys: enter, esc, win+r, ctrl+alt+del, f5, ...")
    key.add_argument("names", nargs="+")
    typ = sub.add_parser("type", help="text, as a US keyboard types it")
    typ.add_argument("text")
    for name in ("move", "moveto"):
        m = sub.add_parser(name, help="the pointer by DX DY" if name == "move" else "the pointer to X Y")
        m.add_argument("x", type=int)
        m.add_argument("y", type=int)
    click = sub.add_parser("click", help="left (default), right or middle; double")
    click.add_argument("how", nargs="*")
    run = sub.add_parser("run", help="a command line, as typed into Run")
    run.add_argument("line")
    get = sub.add_parser("get", help="a file the logged-on user may read")
    get.add_argument("path")
    get.add_argument("file")
    return p


# ── The self-test: a fake machine speaking the protocol ──────────────────


class FakeMachine:
    """The kernel's side, written again from the protocol: parse, check the
    MAC, the boot and the counter, answer signed."""

    def __init__(self, secret, width=4, height=3):
        self.secret = secret
        self.boot = secrets.token_hex(8)
        self.last = 0
        self.log = b"OTW kernel: hello\nOTW kernel: more\n"
        self.typed = []
        self.pixels = [(x * 40, y * 80, 200) for y in range(height) for x in range(width)]
        self.width, self.height = width, height
        self.tamper = False
        self.sock = socket.socket()
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(4)
        self.port = self.sock.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def runs(self):
        out = bytearray()
        flat = [p for p in self.pixels]
        i = 0
        while i < len(flat):
            same = 1
            while i + same < len(flat) and same < 128 and flat[i + same] == flat[i]:
                same += 1
            if same >= 3:
                out += bytes([0x7F + same]) + bytes(flat[i])
                i += same
                continue
            out += bytes([0]) + bytes(flat[i])
            i += 1
        return bytes(out)

    def serve(self):
        while True:
            try:
                conn, _ = self.sock.accept()
            except OSError:
                return
            with conn:
                data = b""
                while b"\r\n\r\n" not in data:
                    chunk = conn.recv(4096)
                    if not chunk:
                        break
                    data += chunk
                head, _, body = data.partition(b"\r\n\r\n")
                lines = head.decode().split("\r\n")
                method, path, _ = lines[0].split(" ")
                h = {k.lower(): v.strip() for k, _, v in (l.partition(":") for l in lines[1:])}
                while len(body) < int(h.get("content-length", 0)):
                    body += conn.recv(4096)
                boot, counter = h["x-otw-boot"], int(h["x-otw-counter"])
                wanted = request_mac(self.secret, method, path, boot, counter, body)
                if not hmac.compare_digest(wanted, bytes.fromhex(h["x-otw-mac"])):
                    answer = b"not signed with this computer's secret"
                    conn.sendall(f"HTTP/1.1 401 Unauthorized\r\nContent-Length: {len(answer)}\r\n\r\n".encode() + answer)
                    continue
                if boot == "-" and path.startswith("/hello?c=") and counter == 0:
                    status, answer = 200, f"{VERSION}\nboot {self.boot}\ncounter {self.last}\nkernel fake\n".encode()
                elif boot != self.boot or counter <= self.last:
                    status, answer = 409, b"stale"
                else:
                    self.last = counter
                    status, answer = self.route(method, path, body)
                mac = response_mac(self.secret, status, method, path, boot, counter, answer)
                if self.tamper:
                    answer = answer + b"!"
                conn.sendall(f"HTTP/1.1 {status} X\r\nContent-Length: {len(answer)}\r\nX-OTW-MAC: {mac.hex()}\r\n\r\n".encode() + answer)

    def route(self, method, path, body):
        if path.startswith("/log?since="):
            since = int(path.split("=")[1])
            return 200, f"otw-log {since} {len(self.log)}\n".encode() + self.log[since:]
        if path == "/stats":
            return 200, b"kernel: fake\n"
        if path == "/shot":
            return 200, f"otw-shot {self.width} {self.height}\n".encode() + self.runs()
        if path in ("/type", "/key", "/run", "/click", "/move", "/moveto"):
            self.typed.append((path, body))
            return 200, b"done"
        if path == "/get":
            return (200, b"file bytes") if body == b"C:\\A.TXT" else (403, b"may not read it")
        return 404, b"no such request"


def self_test():
    import io
    import tempfile

    # The MACs: the same two the kernel's tests pin (proto.rs).
    assert request_mac(b"key", "GET", "/stats", "0123456789abcdef", 5, b"").hex() == "7d85f390176f2704e8433a5e6b67164c2b37ea58245512507d48db94b48e1e9c"
    assert response_mac(b"key", 200, "GET", "/stats", "0123456789abcdef", 5, b"text").hex() == "362ab893a3c5444512a81062ee94612b0a6a98c24c2737eab352a7d57739fc1f"
    # The runs as encode.rs writes them: a literal pair, then a run of 3.
    assert unrun(bytes([0x01, 1, 2, 3, 4, 5, 6, 0x82, 9, 9, 9]), 5) == bytes([1, 2, 3, 4, 5, 6, 9, 9, 9, 9, 9, 9, 9, 9, 9])

    with tempfile.TemporaryDirectory() as home:
        old_home = os.environ.get("HOME")
        os.environ["HOME"] = home
        try:
            stick = os.path.join(home, "stick")
            os.makedirs(os.path.join(stick, "EFI", "BOOT"))
            target, path, kept = setup(stick, "vm")
            assert kept == "made" and os.stat(path).st_mode & 0o777 == 0o600
            assert stat.S_IMODE(os.stat(os.path.dirname(path)).st_mode) == 0o700
            secret = load_secret(path)
            text = open(target).read()
            assert secret.hex() in text and text.startswith("#")
            # Again: the secret kept (another stick for the same machine).
            assert setup(stick, "vm")[2] == "kept" and load_secret(path) == secret
            try:
                setup(home, "vm")
                raise AssertionError("not a boot partition")
            except BridgeError:
                pass
        finally:
            if old_home is None:
                del os.environ["HOME"]
            else:
                os.environ["HOME"] = old_home

    secret = secrets.token_bytes(32)
    machine = FakeMachine(secret)
    bridge = Bridge("127.0.0.1", machine.port, secret, timeout=10)
    out = io.BytesIO()
    ns = parser().parse_args
    command(bridge, ns(["h", "hello"]), out)
    assert b"kernel fake" in out.getvalue()
    out = io.BytesIO()
    command(bridge, ns(["h", "log"]), out)
    assert out.getvalue() == machine.log
    # Following: what came after, from where it stopped.
    out = io.BytesIO()
    since = log_once(bridge, 0, out)
    assert log_once(bridge, since, out) == since
    machine.log += b"OTW kernel: later\n"
    assert log_once(bridge, since, out) == len(machine.log)
    assert out.getvalue() == machine.log
    out = io.BytesIO()
    command(bridge, ns(["h", "stats"]), out)
    assert out.getvalue() == b"kernel: fake\n"
    with tempfile.TemporaryDirectory() as folder:
        file = os.path.join(folder, "s.png")
        command(bridge, ns(["h", "shot", file]), io.BytesIO())
        data = open(file, "rb").read()
        assert data.startswith(b"\x89PNG") and b"IHDR" in data
        at = data.index(b"IDAT")
        size = struct.unpack(">I", data[at - 4 : at])[0]
        raw = zlib.decompress(data[at + 4 : at + 4 + size])
        assert raw[:1] == b"\x00" and raw[1:4] == bytes(machine.pixels[0]) and len(raw) == 3 * (1 + 4 * 3)
        command(bridge, ns(["h", "get", "C:\\A.TXT", file]), io.BytesIO())
        assert open(file, "rb").read() == b"file bytes"
    command(bridge, ns(["h", "type", "Hi!"]), io.BytesIO())
    command(bridge, ns(["h", "key", "ctrl+alt+del", "enter"]), io.BytesIO())
    command(bridge, ns(["h", "click", "right", "double"]), io.BytesIO())
    command(bridge, ns(["h", "move", "5", "-7"]), io.BytesIO())
    command(bridge, ns(["h", "run", "notepad"]), io.BytesIO())
    assert machine.typed == [("/type", b"Hi!"), ("/key", b"ctrl+alt+del enter"), ("/click", b"right double"), ("/move", b"5 -7"), ("/run", b"notepad")]
    # Refused: a file the user may not read (signed 403).
    try:
        command(bridge, ns(["h", "get", "C:\\B.TXT", "/dev/null"]), io.BytesIO())
        raise AssertionError("refused")
    except BridgeError as e:
        assert "403" in str(e)
    # A request sent again is refused (the counter is not new).
    raw = request_bytes(secret, "h", "GET", "/stats", bridge.boot, bridge.counter, b"")
    with socket.create_connection(("127.0.0.1", machine.port)) as sock:
        sock.sendall(raw)
        sock.shutdown(socket.SHUT_WR)
        assert read_answer(sock)[0] == 409
    # Another client moved the counter on: hello again, then it goes.
    machine.last += 100
    command(bridge, ns(["h", "stats"]), io.BytesIO())
    # The wrong secret: refused unsigned.
    try:
        Bridge("127.0.0.1", machine.port, secrets.token_bytes(32), timeout=10).hello()
        raise AssertionError("refused")
    except BridgeError as e:
        assert "401" in str(e) and "unsigned" in str(e)
    # An answer changed on the way (or from another machine): not taken.
    machine.tamper = True
    try:
        bridge.call("GET", "/stats")
        raise AssertionError("tampered")
    except BridgeError as e:
        assert "not signed" in str(e)
    machine.tamper = False
    machine.sock.close()
    # Nothing listening (a port just let go, never listened on): said
    # plainly.
    unused = socket.socket()
    unused.bind(("127.0.0.1", 0))
    free_port = unused.getsockname()[1]
    unused.close()
    try:
        Bridge("127.0.0.1", free_port, secret, timeout=2).hello()
        raise AssertionError("closed")
    except BridgeError as e:
        assert "cannot reach" in str(e)
    print("otw-remote.py: self-test passed")


def main(argv):
    if argv[:1] == ["--self-test"]:
        self_test()
        return 0
    if argv[:1] == ["setup"]:
        p = argparse.ArgumentParser(prog="otw-remote.py setup", description="Switch the bridge on for a stick: write EFI/OTW/BRIDGE.TXT on its boot partition, keep the secret here.")
        p.add_argument("mountpoint")
        p.add_argument("--name", default="default")
        p.add_argument("--new", action="store_true", help="make a new secret even if one is kept for this name")
        a = p.parse_args(argv[1:])
        target, path, kept = setup(a.mountpoint, a.name, a.new)
        print(f"wrote {target}; the secret ({kept}) is in {path}")
        print("unmount the stick (sync) before taking it out; delete that file to switch the bridge off")
        return 0
    args = parser().parse_args(argv)
    bridge = Bridge(args.host, args.port, load_secret(key_path(args.name)), timeout=args.timeout)
    command(bridge, args)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except BridgeError as e:
        print(f"otw-remote.py: {e}", file=sys.stderr)
        sys.exit(1)
    except KeyboardInterrupt:
        sys.exit(130)
