#!/usr/bin/env python3
"""A stand-in for GitHub's releases, to test OTW's updates in a VM, and an
update repository on the local network (#1769, scripts/dev-update-repo.sh).

  fake-release-server.py PORT DIRECTORY [TAG]

Serves DIRECTORY's files as the assets of release TAG:
/releases/download/TAG/NAME. /releases/latest/download/NAME answers with a
redirect (302) there, as github.com does. /releases/otw-repo.json is what
the repository says about itself (its name and key), for OTW's Add
repository form. Without TAG, the release named in DIRECTORY's
otw-update.json, read again on each request (a new publish into
DIRECTORY needs no restart).

It listens on every address (0.0.0.0): a VM on QEMU's user network
reaches this computer at 10.0.2.2, a test machine on the LAN at this
computer's address. For a VM, build the image with
OTW_UPDATE_URL=http://10.0.2.2:PORT/releases and OTW_UPDATE_KEY=<the test
key's public half, 64 hex digits> (see docs/updates.md); a machine on the
LAN adds http://<this computer>:PORT/releases in Settings > Updates.

A client that goes away mid-download (a test machine restarting) is
logged in a line; the server goes on.
"""
import http.server
import json
import os
import sys

LATEST = "/releases/latest/download/"
REPO_INFO = "/releases/otw-repo.json"
CHUNK = 256 * 1024


def tag_of(root):
    with open(os.path.join(root, "otw-update.json"), "rb") as f:
        return json.load(f)["release"]


def make_handler(root, tag):
    """Without TAG, the release is read from otw-update.json on every
    request, so a `publish` into DIR while this serves (#1918) is served
    under its own release's path at once."""

    class Handler(http.server.BaseHTTPRequestHandler):
        def reply(self, code, data=b"", headers=()):
            self.send_response(code)
            for name, value in headers:
                self.send_header(name, value)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def send_file(self, path, content_type):
            size = os.path.getsize(path)
            self.send_response(200)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(size))
            self.end_headers()
            with open(path, "rb") as f:
                while True:
                    chunk = f.read(CHUNK)
                    if not chunk:
                        break
                    self.wfile.write(chunk)

        def do_GET(self):
            try:
                try:
                    here = f"/releases/download/{tag or tag_of(root)}/"
                except (OSError, ValueError, KeyError, TypeError):
                    # Between publish's removal of the old manifest and
                    # its writing of the new one.
                    return self.reply(503, headers=[("Retry-After", "1")])
                if self.path.startswith(LATEST):
                    return self.reply(302, headers=[("Location", here + self.path[len(LATEST):])])
                if self.path == REPO_INFO:
                    name, content_type = "otw-repo.json", "application/json"
                elif self.path.startswith(here):
                    name, content_type = self.path[len(here):], "application/octet-stream"
                else:
                    name, content_type = "", ""
                path = os.path.join(root, name)
                if not name or "/" in name or "\\" in name or name.startswith(".") or not os.path.isfile(path):
                    return self.reply(404)
                self.send_file(path, content_type)
            except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError, TimeoutError) as error:
                self.close_connection = True
                sys.stderr.write(f"{self.client_address[0]} went away during {self.path}: {error.__class__.__name__}\n")

    return Handler


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        # A client that disconnects is not the server's failure.
        error = sys.exc_info()[1]
        if isinstance(error, (ConnectionError, TimeoutError)):
            sys.stderr.write(f"{client_address[0]} went away: {error.__class__.__name__}\n")
            return
        super().handle_error(request, client_address)


def main():
    if len(sys.argv) not in (3, 4):
        sys.exit(__doc__)
    port, root = int(sys.argv[1]), sys.argv[2]
    tag = sys.argv[3] if len(sys.argv) == 4 else None
    server = Server(("0.0.0.0", port), make_handler(root, tag))
    print(f"Serving {root} as release {tag or tag_of(root) + ' (or what a later publish names)'} at http://<this computer>:{server.server_address[1]}/releases", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
